//! The shell's Bluetooth pairing agent (BlueZ `org.bluez.Agent1`, capability DisplayYesNo),
//! registered as the default agent. Without one, BlueZ rejects pairing from a phone
//! ("Authentication attempt without agent"). A pairing code is shown on screen to confirm;
//! a confirmed device is trusted right away, so its audio and hands-free profiles connect
//! without asking again.

use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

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
    fn ask(&self, path: &ObjectPath<'_>, code: Option<u32>) -> Result<(), AgentError> {
        let (name, mac) = self.device(path);
        let (reply, answer) = mpsc::channel();
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(AppEvent::BtPrompt(Prompt {
                name: name.clone(),
                mac: mac.clone(),
                code,
                reply,
            }));
        }
        match answer.recv_timeout(ANSWER_WITHIN) {
            Ok(true) => {
                info!(%name, "bluetooth: pairing confirmed");
                if let Err(e) = system::bluetooth::set_trusted(&self.conn, &mac, true) {
                    warn!(%name, "bluetooth: trust: {e:#}");
                }
                Ok(())
            }
            Ok(false) => Err(AgentError::Rejected),
            Err(_) => Err(AgentError::Canceled),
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

    fn request_confirmation(&self, device: ObjectPath<'_>, passkey: u32) -> Result<(), AgentError> {
        self.ask(&device, Some(passkey))
    }

    fn request_authorization(&self, device: ObjectPath<'_>) -> Result<(), AgentError> {
        self.ask(&device, None)
    }

    fn authorize_service(&self, device: ObjectPath<'_>, _uuid: String) -> Result<(), AgentError> {
        // A paired device may use its services (trusted ones never get here).
        if self.is_paired(&device) {
            Ok(())
        } else {
            Err(AgentError::Rejected)
        }
    }

    fn cancel(&self) {}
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
