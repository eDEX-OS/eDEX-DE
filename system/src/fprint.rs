//! Fingerprint enrolment via fprintd's D-Bus API (net.reactivated.Fprint).

use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use futures_util::future::Either;
use futures_util::StreamExt;
use zbus::blocking::Connection;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FprintState {
    pub available: bool,
    pub device: String,
    pub enrolled: Vec<String>,
}

pub const FINGERS: [&str; 10] = [
    "left-thumb",
    "left-index-finger",
    "left-middle-finger",
    "left-ring-finger",
    "left-little-finger",
    "right-thumb",
    "right-index-finger",
    "right-middle-finger",
    "right-ring-finger",
    "right-little-finger",
];

fn device(conn: &Connection) -> Result<zbus::blocking::Proxy<'static>> {
    let manager = zbus::blocking::Proxy::new(
        conn,
        "net.reactivated.Fprint",
        "/net/reactivated/Fprint/Manager",
        "net.reactivated.Fprint.Manager",
    )?;
    let path: zbus::zvariant::OwnedObjectPath = manager.call("GetDefaultDevice", &())?;
    Ok(zbus::blocking::Proxy::new(
        conn,
        "net.reactivated.Fprint",
        path,
        "net.reactivated.Fprint.Device",
    )?)
}

pub fn query(user: &str) -> FprintState {
    let Ok(conn) = Connection::system() else {
        return FprintState::default();
    };
    let Ok(dev) = device(&conn) else {
        return FprintState::default();
    };
    let name: String = dev.get_property("name").unwrap_or_default();
    let enrolled: Vec<String> = dev
        .call("ListEnrolledFingers", &(user,))
        .unwrap_or_default();
    FprintState {
        available: true,
        device: name,
        enrolled,
    }
}

/// Delete all enrolled fingerprints for the user.
pub fn delete_all(user: &str) -> Result<()> {
    let conn = Connection::system()?;
    let dev = device(&conn)?;
    dev.call::<_, _, ()>("Claim", &(user,))?;
    let res = dev
        .call::<_, _, ()>("DeleteEnrolledFingers2", &())
        .or_else(|_| dev.call::<_, _, ()>("DeleteEnrolledFingers", &(user,)));
    let _ = dev.call::<_, _, ()>("Release", &());
    res.context("deleting fingerprints")
}

/// Give up on an enrolment when the reader reports nothing for this long (nobody touching it).
pub const ENROL_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// What waiting for the next fprintd `EnrollStatus` gave.
#[derive(Debug, PartialEq)]
enum Next {
    Status(String, bool),
    Ended,
    TimedOut,
}

/// Feed statuses to `progress` until fprintd says the enrolment is done. `next` waits at most
/// the given time for one status. Ok(true) means completed; an idle reader ends it with an
/// error instead of waiting forever (that used to block the system worker indefinitely).
fn drive(
    mut next: impl FnMut(Duration) -> Result<Next>,
    progress: &dyn Fn(String),
    idle: Duration,
) -> Result<()> {
    loop {
        match next(idle)? {
            Next::Status(status, done) => {
                progress(status.clone());
                if done {
                    if status == "enroll-completed" {
                        return Ok(());
                    }
                    return Err(anyhow!("enrolment ended: {status}"));
                }
            }
            Next::Ended => return Err(anyhow!("fprintd signal stream ended")),
            Next::TimedOut => {
                return Err(anyhow!(
                    "timed out: the reader was not touched for {} s",
                    idle.as_secs()
                ))
            }
        }
    }
}

/// Enrol a finger interactively; `progress` receives fprintd status strings
/// ("enroll-stage-passed", "enroll-completed", …). Blocks until completion, or until the reader
/// has been idle for [`ENROL_IDLE_TIMEOUT`].
pub fn enroll(user: &str, finger: &str, progress: &dyn Fn(String)) -> Result<()> {
    if !FINGERS.contains(&finger) {
        return Err(anyhow!("unknown finger {finger}"));
    }
    let conn = Connection::system()?;
    let dev = device(&conn)?;
    dev.call::<_, _, ()>("Claim", &(user,))?;
    let result = (|| -> Result<()> {
        // Subscribe before starting: a status sent between EnrollStart's reply and the match
        // rule being added would be lost, and a lost final status would leave this waiting.
        let mut signals = async_io::block_on(dev.inner().receive_signal("EnrollStatus"))?;
        dev.call::<_, _, ()>("EnrollStart", &(finger,))?;
        let res = drive(
            |idle| {
                let waited = async_io::block_on(futures_util::future::select(
                    signals.next(),
                    async_io::Timer::after(idle),
                ));
                Ok(match waited {
                    Either::Left((Some(msg), _)) => {
                        let (status, done): (String, bool) = msg.body().deserialize()?;
                        Next::Status(status, done)
                    }
                    Either::Left((None, _)) => Next::Ended,
                    Either::Right(_) => Next::TimedOut,
                })
            },
            progress,
            ENROL_IDLE_TIMEOUT,
        );
        // Always stop: after a timeout or error the device would otherwise stay enrolling.
        let stopped = dev.call::<_, _, ()>("EnrollStop", &());
        res?;
        stopped?;
        Ok(())
    })();
    let _ = dev.call::<_, _, ()>("Release", &());
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn run(script: Vec<Next>) -> (Result<()>, Vec<String>) {
        let mut it = script.into_iter();
        let seen = RefCell::new(Vec::new());
        let res = drive(
            |_| Ok(it.next().unwrap_or(Next::TimedOut)),
            &|s| seen.borrow_mut().push(s),
            Duration::from_secs(60),
        );
        (res, seen.into_inner())
    }

    #[test]
    fn completes() {
        let (res, seen) = run(vec![
            Next::Status("enroll-stage-passed".into(), false),
            Next::Status("enroll-completed".into(), true),
        ]);
        assert!(res.is_ok());
        assert_eq!(seen, ["enroll-stage-passed", "enroll-completed"]);
    }

    #[test]
    fn idle_reader_times_out_instead_of_hanging() {
        let (res, seen) = run(vec![Next::Status("enroll-stage-passed".into(), false)]);
        let err = format!("{:#}", res.unwrap_err());
        assert!(err.contains("timed out"), "{err}");
        assert_eq!(seen, ["enroll-stage-passed"]);
    }

    #[test]
    fn failed_or_ended_is_an_error() {
        let (res, _) = run(vec![Next::Status("enroll-failed".into(), true)]);
        assert!(res.is_err());
        let (res, _) = run(vec![Next::Ended]);
        assert!(res.is_err());
    }
}
