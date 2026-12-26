//! The shell's Bluetooth pairing agent (BlueZ `org.bluez.Agent1`, capability DisplayYesNo),
//! registered as the default agent. Without one, BlueZ rejects pairing from a phone
//! ("Authentication attempt without agent"). A pairing code is shown on screen to confirm;
//! a confirmed device is trusted right away, so its audio and hands-free profiles connect
//! without asking again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use calloop::channel;
use tracing::{info, warn};
use zbus::{interface, zvariant::ObjectPath};

use crate::events::AppEvent;

const AGENT_PATH: &str = "/org/edex/BluetoothAgent";
/// BlueZ gives up on a pairing after about 30 s; answer before that.
const ANSWER_WITHIN: Duration = Duration::from_secs(28);

/// A question for the user: pair with `name`, showing `code` (6 digits) when there is one.
#[derive(Debug)]
pub struct Prompt {
    pub name: String,
    pub mac: String,
    pub code: Option<u32>,
    pub reply: mpsc::Sender<bool>,
    /// Set once the request is over on BlueZ's side (the other device cancelled, or it timed
    /// out): the on-screen request should go away.
    pub closed: Arc<AtomicBool>,
}

impl Prompt {
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

/// How a pending request ended.
#[derive(Debug, PartialEq)]
enum Answer {
    Yes,
    No,
    /// Cancelled by BlueZ, timed out, or the question was dropped unanswered.
    Gone,
}

/// Wait for the user's answer without blocking the connection's executor, so BlueZ's `Cancel`
/// (which sets `closed`) can be handled meanwhile.
async fn wait_answer(
    answer: mpsc::Receiver<bool>,
    closed: &AtomicBool,
    within: Duration,
) -> Answer {
    let deadline = Instant::now() + within;
    loop {
        match answer.try_recv() {
            Ok(true) => return Answer::Yes,
            Ok(false) => return Answer::No,
            Err(mpsc::TryRecvError::Disconnected) => return Answer::Gone,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if closed.load(Ordering::SeqCst) || Instant::now() >= deadline {
            return Answer::Gone;
        }
        async_io::Timer::after(Duration::from_millis(100)).await;
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected,
    Canceled,
}

struct Agent {
    tx: Arc<Mutex<channel::Sender<AppEvent>>>,
    /// A second connection for lookups: the agent's own one is busy while a handler runs.
    conn: zbus::blocking::Connection,
    /// The request on screen now, closed by `Cancel`.
    pending: Mutex<Option<Arc<AtomicBool>>>,
}

impl Agent {
    /// The device's name and address, from BlueZ.
    fn device(&self, path: &ObjectPath<'_>) -> (String, String) {
        let props =
            zbus::blocking::Proxy::new(&self.conn, "org.bluez", path.as_str(), "org.bluez.Device1");
        let (name, mac) = match props {
            Ok(p) => (
                p.get_property::<String>("Alias").unwrap_or_default(),
                p.get_property::<String>("Address").unwrap_or_default(),
            ),
            Err(_) => (String::new(), String::new()),
        };
        (if name.is_empty() { mac.clone() } else { name }, mac)
    }

    /// Ask on screen and wait for the answer; a yes trusts the device.
    async fn ask(&self, path: &ObjectPath<'_>, code: Option<u32>) -> Result<(), AgentError> {
        let (name, mac) = self.device(path);
        let (reply, answer) = mpsc::channel();
        let closed = Arc::new(AtomicBool::new(false));
        if let Ok(mut p) = self.pending.lock() {
            *p = Some(closed.clone());
        }
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(AppEvent::BtPrompt(Prompt {
                name: name.clone(),
                mac: mac.clone(),
                code,
                reply,
                closed: closed.clone(),
            }));
        }
        let got = wait_answer(answer, &closed, ANSWER_WITHIN).await;
        // Over either way: take it off the screen.
        closed.store(true, Ordering::SeqCst);
        if let Ok(mut p) = self.pending.lock() {
            if p.as_ref().is_some_and(|c| Arc::ptr_eq(c, &closed)) {
                *p = None;
            }
        }
        match got {
            Answer::Yes => {
                info!(%name, "bluetooth: pairing confirmed");
                if let Err(e) = system::bluetooth::set_trusted(&self.conn, &mac, true) {
                    warn!(%name, "bluetooth: trust: {e:#}");
                }
                Ok(())
            }
            Answer::No => Err(AgentError::Rejected),
            Answer::Gone => Err(AgentError::Canceled),
        }
    }

    fn is_paired(&self, path: &ObjectPath<'_>) -> bool {
        zbus::blocking::Proxy::new(&self.conn, "org.bluez", path.as_str(), "org.bluez.Device1")
            .and_then(|p| p.get_property::<bool>("Paired"))
            .unwrap_or(false)
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    fn request_pin_code(&self, _device: ObjectPath<'_>) -> Result<String, AgentError> {
        // Legacy PIN devices (very old keyboards) aren't supported.
        Err(AgentError::Rejected)
    }

    fn display_pin_code(&self, _device: ObjectPath<'_>, _pincode: String) {}

    fn request_passkey(&self, _device: ObjectPath<'_>) -> Result<u32, AgentError> {
        Err(AgentError::Rejected)
    }

    fn display_passkey(&self, _device: ObjectPath<'_>, _passkey: u32, _entered: u16) {}

    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
    ) -> Result<(), AgentError> {
        self.ask(&device, Some(passkey)).await
    }

    async fn request_authorization(&self, device: ObjectPath<'_>) -> Result<(), AgentError> {
        self.ask(&device, None).await
    }

    fn authorize_service(&self, device: ObjectPath<'_>, _uuid: String) -> Result<(), AgentError> {
        // A paired device may use its services (trusted ones never get here).
        if self.is_paired(&device) {
            Ok(())
        } else {
            Err(AgentError::Rejected)
        }
    }

    /// The other device (or BlueZ) gave up on the request: dismiss it on screen.
    fn cancel(&self) {
        if let Some(c) = self.pending.lock().ok().and_then(|mut p| p.take()) {
            info!("bluetooth: pairing request cancelled");
            c.store(true, Ordering::SeqCst);
        }
    }
}

/// Register the agent on the system bus as BlueZ's default; quietly nothing without BlueZ.
/// Runs on its own thread (the agent blocks while the user decides).
pub fn start(tx: channel::Sender<AppEvent>) {
    std::thread::Builder::new()
        .name("bt-agent".into())
        .spawn(move || {
            if let Err(e) = run(tx) {
                info!("bluetooth agent not registered: {e:#}");
            }
        })
        .ok();
}

fn run(tx: channel::Sender<AppEvent>) -> anyhow::Result<()> {
    let conn = zbus::blocking::Connection::system()?;
    let agent = Agent {
        tx: Arc::new(Mutex::new(tx)),
        conn: zbus::blocking::Connection::system()?,
        pending: Mutex::new(None),
    };
    conn.object_server().at(AGENT_PATH, agent)?;
    let manager =
        zbus::blocking::Proxy::new(&conn, "org.bluez", "/org/bluez", "org.bluez.AgentManager1")?;
    let path = ObjectPath::try_from(AGENT_PATH)?;
    manager.call_method("RegisterAgent", &(&path, "DisplayYesNo"))?;
    manager.call_method("RequestDefaultAgent", &(&path,))?;
    info!("bluetooth: pairing agent registered (DisplayYesNo)");
    // Keep the connection (and with it the agent) alive for the whole session.
    loop {
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_is_returned() {
        for yes in [true, false] {
            let (tx, rx) = mpsc::channel();
            let closed = AtomicBool::new(false);
            tx.send(yes).unwrap();
            let got = async_io::block_on(wait_answer(rx, &closed, Duration::from_secs(5)));
            assert_eq!(got, if yes { Answer::Yes } else { Answer::No });
        }
    }

    #[test]
    fn cancel_ends_the_wait_early() {
        let (_tx, rx) = mpsc::channel::<bool>();
        let closed = Arc::new(AtomicBool::new(false));
        let c2 = closed.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            c2.store(true, Ordering::SeqCst);
        });
        let t = Instant::now();
        let got = async_io::block_on(wait_answer(rx, &closed, Duration::from_secs(20)));
        assert_eq!(got, Answer::Gone);
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn times_out_or_dropped_is_gone() {
        let closed = AtomicBool::new(false);
        let (_tx, rx) = mpsc::channel::<bool>();
        let got = async_io::block_on(wait_answer(rx, &closed, Duration::from_millis(50)));
        assert_eq!(got, Answer::Gone);
        let (tx, rx) = mpsc::channel::<bool>();
        drop(tx);
        let got = async_io::block_on(wait_answer(rx, &closed, Duration::from_secs(20)));
        assert_eq!(got, Answer::Gone);
    }
}
