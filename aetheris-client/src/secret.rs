//! The device token in the freedesktop Secret Service (KWallet's `ksecretd`, gnome-keyring, …),
//! over the session bus with zbus (blocking). Items live in the default collection with the
//! attributes `{"application": "edex-de", "service": "aetheris", "url": <instance url>}`; secrets go
//! over a `plain` session (the bus is local to the user's session).
//!
//! A locked collection or item is unlocked through the service's prompt (the keyring asks for its
//! password); these calls can block until the owner answers, up to [`PROMPT_TIMEOUT`].

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const DEST: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
const PROMPT_IFACE: &str = "org.freedesktop.Secret.Prompt";
const DEFAULT_ALIAS_PATH: &str = "/org/freedesktop/secrets/aliases/default";

/// How long an unlock prompt may stay open.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(300);

/// The lookup attributes of the token for `url`.
pub fn attributes(url: &str) -> HashMap<String, String> {
    attributes_for("aetheris", url)
}

/// Lookup attributes of an eDEX-DE secret: `application=edex-de`, `service`, `url` (the key).
pub fn attributes_for(service: &str, key: &str) -> HashMap<String, String> {
    HashMap::from([
        ("application".to_string(), "edex-de".to_string()),
        ("service".to_string(), service.to_string()),
        ("url".to_string(), key.to_string()),
    ])
}

/// The item's label, as wallet managers show it.
pub fn label(url: &str) -> String {
    format!("eDEX-DE: Aetheris device token ({url})")
}

/// The `(oayays)` Secret struct: session, parameters, value, content type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// Builds the Secret struct for `token` in a `plain` session.
pub fn secret_struct(session: OwnedObjectPath, token: &str) -> Secret {
    (
        session,
        Vec::new(),
        token.as_bytes().to_vec(),
        "text/plain".to_string(),
    )
}

fn is_root(p: &OwnedObjectPath) -> bool {
    p.as_str() == "/"
}

fn proxy(conn: &Connection, path: &str, iface: &'static str) -> Result<Proxy<'static>> {
    Proxy::new(conn, DEST, path.to_string(), iface)
        .with_context(|| format!("Secret Service proxy for {path}"))
}

/// Runs a prompt and waits for `Completed`; returns its result, or an error when dismissed.
fn run_prompt(conn: &Connection, prompt: &OwnedObjectPath) -> Result<OwnedValue> {
    let p = proxy(conn, prompt.as_str(), PROMPT_IFACE)?;
    let mut signals = p
        .receive_signal("Completed")
        .context("subscribing to the prompt")?;
    p.call_method("Prompt", &("",))
        .context("showing the Secret Service prompt")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = signals
            .next()
            .ok_or_else(|| anyhow!("the prompt went away"))
            .and_then(|m| {
                m.body()
                    .deserialize::<(bool, OwnedValue)>()
                    .context("prompt result")
            });
        let _ = tx.send(r);
    });
    let (dismissed, result) = rx
        .recv_timeout(PROMPT_TIMEOUT)
        .map_err(|_| anyhow!("the Secret Service prompt was not answered"))??;
    if dismissed {
        bail!("the Secret Service prompt was dismissed");
    }
    Ok(result)
}

struct Service<'c> {
    conn: &'c Connection,
    service: Proxy<'static>,
    session: OwnedObjectPath,
}

impl<'c> Service<'c> {
    fn open(conn: &'c Connection) -> Result<Self> {
        let service = proxy(conn, SERVICE_PATH, SERVICE_IFACE)?;
        let (_, session): (OwnedValue, OwnedObjectPath) = service
            .call("OpenSession", &("plain", Value::from("")))
            .context("opening a Secret Service session (is a keyring running?)")?;
        Ok(Service {
            conn,
            service,
            session,
        })
    }

    /// Unlocks `paths`, through a prompt when the service asks for one.
    fn unlock(&self, paths: &[OwnedObjectPath]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = self
            .service
            .call("Unlock", &(paths,))
            .context("unlocking the keyring")?;
        if !is_root(&prompt) {
            run_prompt(self.conn, &prompt)?;
        }
        Ok(())
    }

    /// The default collection, unlocked; created when there is none.
    fn default_collection(&self) -> Result<OwnedObjectPath> {
        let alias: OwnedObjectPath = self
            .service
            .call("ReadAlias", &("default",))
            .context("reading the default collection")?;
        let collection = if is_root(&alias) {
            // No default yet: ask the service to create one (it prompts for a password).
            let props = HashMap::from([(
                "org.freedesktop.Secret.Collection.Label",
                Value::from("Default keyring"),
            )]);
            let (path, prompt): (OwnedObjectPath, OwnedObjectPath) = self
                .service
                .call("CreateCollection", &(props, "default"))
                .context("creating the default collection")?;
            if is_root(&path) && !is_root(&prompt) {
                let v = run_prompt(self.conn, &prompt)?;
                OwnedObjectPath::try_from(v)
                    .ok()
                    .filter(|p| !is_root(p))
                    .unwrap_or_else(|| {
                        OwnedObjectPath::try_from(DEFAULT_ALIAS_PATH).expect("valid path")
                    })
            } else {
                path
            }
        } else {
            alias
        };
        self.unlock(std::slice::from_ref(&collection))?;
        Ok(collection)
    }

    /// Items matching `attrs`, unlocked.
    fn search(&self, attrs: &HashMap<String, String>) -> Result<Vec<OwnedObjectPath>> {
        let (mut unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = self
            .service
            .call("SearchItems", &(attrs,))
            .context("searching the keyring")?;
        if !locked.is_empty() {
            self.unlock(&locked)?;
            unlocked.extend(locked);
        }
        Ok(unlocked)
    }

    fn store(&self, attrs: HashMap<String, String>, label: String, token: &str) -> Result<()> {
        let collection = self.default_collection()?;
        let c = proxy(self.conn, collection.as_str(), COLLECTION_IFACE)?;
        let props: HashMap<&str, Value> = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from(label)),
            ("org.freedesktop.Secret.Item.Attributes", Value::from(attrs)),
        ]);
        let secret = secret_struct(self.session.clone(), token);
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = c
            .call("CreateItem", &(props, secret, true))
            .context("storing the token")?;
        if !is_root(&prompt) {
            run_prompt(self.conn, &prompt)?;
        }
        Ok(())
    }

    fn load(&self, attrs: &HashMap<String, String>) -> Result<Option<String>> {
        for item in self.search(attrs)? {
            let p = proxy(self.conn, item.as_str(), ITEM_IFACE)?;
            let secret: Secret = p
                .call("GetSecret", &(&self.session,))
                .context("reading the token")?;
            let token = String::from_utf8(secret.2).context("the stored token is not UTF-8")?;
            if !token.is_empty() {
                return Ok(Some(token));
            }
        }
        Ok(None)
    }

    fn delete(&self, attrs: &HashMap<String, String>) -> Result<()> {
        for item in self.search(attrs)? {
            let p = proxy(self.conn, item.as_str(), ITEM_IFACE)?;
            let prompt: OwnedObjectPath = p.call("Delete", &()).context("deleting the token")?;
            if !is_root(&prompt) {
                run_prompt(self.conn, &prompt)?;
            }
        }
        Ok(())
    }
}

impl Drop for Service<'_> {
    fn drop(&mut self) {
        if let Ok(s) = proxy(
            self.conn,
            self.session.as_str(),
            "org.freedesktop.Secret.Session",
        ) {
            let _ = s.call_method("Close", &());
        }
    }
}

fn session_bus() -> Result<Connection> {
    Connection::session().context("connecting to the session bus")
}

/// Stores (or replaces) the token for `url`.
pub fn store(url: &str, token: &str) -> anyhow::Result<()> {
    store_on(&session_bus()?, url, token)
}

/// The stored token for `url`, if any.
pub fn load(url: &str) -> anyhow::Result<Option<String>> {
    load_on(&session_bus()?, url)
}

/// Deletes the stored token(s) for `url`.
pub fn delete(url: &str) -> anyhow::Result<()> {
    delete_on(&session_bus()?, url)
}

/// [`store`] on a given bus connection.
pub fn store_on(conn: &Connection, url: &str, token: &str) -> anyhow::Result<()> {
    Service::open(conn)?.store(attributes(url), label(url), token)
}

/// [`load`] on a given bus connection.
pub fn load_on(conn: &Connection, url: &str) -> anyhow::Result<Option<String>> {
    Service::open(conn)?.load(&attributes(url))
}

/// [`delete`] on a given bus connection.
pub fn delete_on(conn: &Connection, url: &str) -> anyhow::Result<()> {
    Service::open(conn)?.delete(&attributes(url))
}

/// Store (or replace) any eDEX-DE secret: `service` and `key` find it again; `label` is what
/// wallet managers show.
pub fn store_secret(service: &str, key: &str, label: &str, value: &str) -> anyhow::Result<()> {
    Service::open(&session_bus()?)?.store(attributes_for(service, key), label.to_string(), value)
}

/// A secret stored with [`store_secret`].
pub fn load_secret(service: &str, key: &str) -> anyhow::Result<Option<String>> {
    Service::open(&session_bus()?)?.load(&attributes_for(service, key))
}

/// Delete secrets stored with [`store_secret`].
pub fn delete_secret(service: &str, key: &str) -> anyhow::Result<()> {
    Service::open(&session_bus()?)?.delete(&attributes_for(service, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{serialized::Context as Ctx, to_bytes, Type, LE};

    #[test]
    fn attributes_and_label() {
        let a = attributes("https://aetheris.example.com");
        assert_eq!(a.len(), 3);
        assert_eq!(a["application"], "edex-de");
        assert_eq!(a["service"], "aetheris");
        assert_eq!(a["url"], "https://aetheris.example.com");
        assert!(label("https://x.y").contains("https://x.y"));
    }

    #[test]
    fn wire_signatures() {
        assert_eq!(Secret::SIGNATURE.to_string(), "(oayays)");
        assert_eq!(<HashMap<String, String>>::SIGNATURE.to_string(), "a{ss}");
        let props: HashMap<&str, Value> = HashMap::from([(
            "org.freedesktop.Secret.Item.Attributes",
            Value::from(attributes("u")),
        )]);
        assert_eq!(<HashMap<&str, Value>>::SIGNATURE.to_string(), "a{sv}");
        let v = &props["org.freedesktop.Secret.Item.Attributes"];
        assert_eq!(v.value_signature().to_string(), "a{ss}");
        // The secret serialises with the token bytes as-is.
        let s = secret_struct(OwnedObjectPath::try_from("/s/1").unwrap(), "adv_x");
        let ctx = Ctx::new_dbus(LE, 0);
        let bytes = to_bytes(ctx, &s).unwrap();
        assert!(bytes.windows(5).any(|w| w == b"adv_x"));
    }
}
