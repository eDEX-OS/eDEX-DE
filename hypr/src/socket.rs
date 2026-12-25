//! `.socket.sock`: hyprctl-style requests. Each request opens a fresh connection and closes
//! it immediately, as the IPC documentation requires.

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::Duration,
};

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;

use crate::model::{ClientInfo, MonitorInfo, WorkspaceInfo};

/// Hidden special workspace that holds minimized windows.
pub const MINIMIZED_WORKSPACE: &str = "special:minimized";

#[derive(Clone, Debug)]
pub struct HyprSocket {
    path: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
struct RawWorkspaceRef {
    /// Hyprland 0.57.2 leaves `id` out for special workspaces (they carry an `address`).
    #[serde(default)]
    id: Option<i32>,
    #[serde(default)]
    name: String,
}

impl RawWorkspaceRef {
    fn id(&self) -> i32 {
        ws_id(self.id, &self.name)
    }
}

/// A workspace id, from Hyprland's or derived from the name when it is missing: normal
/// workspaces are named by their number; special ones get a stable negative id.
pub(crate) fn ws_id(id: Option<i32>, name: &str) -> i32 {
    if let Some(id) = id {
        return id;
    }
    if let Ok(n) = name.parse::<i32>() {
        return n;
    }
    let h = name
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    -100 - (h % 100_000) as i32
}

#[derive(Debug, Clone, Deserialize)]
struct RawMonitor {
    id: i32,
    name: String,
    #[serde(default)]
    description: String,
    width: u32,
    height: u32,
    #[serde(rename = "refreshRate")]
    refresh_rate: f32,
    x: i32,
    y: i32,
    scale: f32,
    #[serde(default)]
    focused: bool,
    #[serde(rename = "activeWorkspace")]
    active_workspace: RawWorkspaceRef,
    #[serde(default)]
    transform: i32,
    #[serde(rename = "dpmsStatus", default = "default_true")]
    dpms: bool,
    #[serde(default)]
    disabled: bool,
    #[serde(rename = "availableModes", default)]
    available_modes: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
struct RawWorkspace {
    #[serde(default)]
    id: Option<i32>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    monitor: String,
    #[serde(default)]
    windows: u32,
    #[serde(rename = "hasfullscreen", default)]
    has_fullscreen: bool,
    #[serde(rename = "lastwindowtitle", default)]
    last_window_title: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RawClient {
    address: String,
    #[serde(default = "default_true")]
    mapped: bool,
    #[serde(default)]
    hidden: bool,
    workspace: RawWorkspaceRef,
    #[serde(default)]
    floating: bool,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    fullscreen: i32,
    #[serde(default)]
    at: [i32; 2],
    #[serde(default)]
    size: [i32; 2],
    #[serde(default)]
    monitor: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ActiveWindow {
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub fullscreen: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Bind {
    #[serde(default)]
    pub modmask: u32,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub dispatcher: String,
    #[serde(default)]
    pub arg: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Layer {
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub address: String,
}

impl HyprSocket {
    /// Connect to the running instance named by the environment.
    pub fn from_env() -> Option<Self> {
        let path = crate::instance_dir()?.join(".socket.sock");
        path.exists().then_some(Self { path })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Send a raw request (e.g. `j/monitors`, or `dispatch <lua>` — since 0.55 dispatch takes a
    /// Lua expression such as `hl.dsp.focus({ workspace = 2 })`).
    pub fn request(&self, command: &str) -> Result<String> {
        let mut stream = UnixStream::connect(&self.path)
            .with_context(|| format!("connecting to {}", self.path.display()))?;
        stream.set_read_timeout(Some(Duration::from_secs(4)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        stream.write_all(command.as_bytes())?;
        stream.flush()?;
        // Titles are raw bytes (an X11 app's Latin-1 `WM_NAME`, say) that Hyprland copies into
        // its JSON unchecked: one bad byte must not fail the whole `clients` query.
        let mut out = Vec::new();
        stream.read_to_end(&mut out)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn json<T: for<'de> Deserialize<'de>>(&self, command: &str) -> Result<T> {
        let raw = self.request(&format!("j/{command}"))?;
        serde_json::from_str(&raw).with_context(|| {
            format!(
                "parsing `{command}` reply: {}",
                raw.chars().take(200).collect::<String>()
            )
        })
    }

    /// Switch to workspace `id`.
    pub fn focus_workspace(&self, id: i32) -> Result<()> {
        self.dispatch(&format!("hl.dsp.focus({{ workspace = {id} }})"))
    }

    /// Switch to the first empty workspace.
    pub fn focus_empty_workspace(&self) -> Result<()> {
        self.dispatch("hl.dsp.focus({ workspace = \"empty\" })")
    }

    /// Run a shell command through Hyprland (`sh -c`), so it opens on the current workspace.
    pub fn exec(&self, cmd: &str) -> Result<()> {
        self.dispatch(&format!("hl.dsp.exec_cmd({})", lua_string(cmd)))
    }

    /// Quit the Hyprland session.
    pub fn exit(&self) -> Result<()> {
        self.dispatch("hl.dsp.exit()")
    }

    /// All mapped windows, in Hyprland's order (oldest first).
    pub fn clients(&self) -> Result<Vec<ClientInfo>> {
        let raw: Vec<RawClient> = self.json("clients")?;
        Ok(raw
            .into_iter()
            .filter(|c| c.mapped && !c.hidden)
            .map(|c| ClientInfo {
                address: c.address,
                class: c.class,
                title: c.title,
                workspace_id: c.workspace.id(),
                workspace: c.workspace.name,
                floating: c.floating,
                fullscreen: c.fullscreen,
                at: c.at,
                size: c.size,
                monitor: c.monitor,
            })
            .collect())
    }

    /// Close a window politely (like its own close button).
    pub fn close_window(&self, address: &str) -> Result<()> {
        self.dispatch(&format!(
            "hl.dsp.window.close({{ window = {} }})",
            window_selector(address)
        ))
    }

    /// Toggle the maximized state: the window fills the area left by the shell's panels.
    pub fn toggle_maximized(&self, address: &str) -> Result<()> {
        self.dispatch(&format!(
            "hl.dsp.window.fullscreen({{ action = \"toggle\", mode = \"maximized\", window = {} }})",
            window_selector(address)
        ))
    }

    /// Minimize: park the window on the hidden minimized workspace (`follow = false`, or
    /// Hyprland opens the special workspace on top).
    pub fn minimize_window(&self, address: &str) -> Result<()> {
        self.dispatch(&format!(
            "hl.dsp.window.move({{ workspace = {}, window = {}, follow = false }})",
            lua_string(MINIMIZED_WORKSPACE),
            window_selector(address)
        ))
    }

    /// Bring a window to workspace `workspace` (e.g. back from minimized) and focus it.
    pub fn restore_window(&self, address: &str, workspace: i32) -> Result<()> {
        self.dispatch(&format!(
            "hl.dsp.window.move({{ workspace = {workspace}, window = {}, follow = false }})",
            window_selector(address)
        ))?;
        self.focus_window(address)
    }

    pub fn focus_window(&self, address: &str) -> Result<()> {
        self.dispatch(&format!(
            "hl.dsp.focus({{ window = {} }})",
            window_selector(address)
        ))
    }

    /// Number of windows on the focused workspace (queried live).
    pub fn active_workspace_windows(&self) -> Result<u32> {
        let v: serde_json::Value = self.json("activeworkspace")?;
        Ok(v.get("windows").and_then(|w| w.as_u64()).unwrap_or(0) as u32)
    }

    /// Dispatch a Lua expression (`hl.dsp.…`); Hyprland answers `ok` on success.
    pub fn dispatch(&self, dispatcher: &str) -> Result<()> {
        let reply = self.request(&format!("dispatch {dispatcher}"))?;
        if reply.trim() == "ok" {
            Ok(())
        } else {
            Err(anyhow!("dispatch `{dispatcher}` failed: {}", reply.trim()))
        }
    }

    /// Evaluate a Lua snippet in the compositor (`hyprctl eval`).
    pub fn eval(&self, lua: &str) -> Result<String> {
        self.request(&format!("eval {lua}"))
    }

    /// Apply a config option at runtime, e.g. `("general.gaps_in", "4")`.
    pub fn set_option(&self, key: &str, value: &str) -> Result<()> {
        let reply = self.eval(&format!("hl.config({{ [\"{key}\"] = {value} }})"))?;
        if reply.contains("error") || reply.contains("Error") {
            Err(anyhow!("setting {key}: {}", reply.trim()))
        } else {
            Ok(())
        }
    }

    pub fn reload(&self) -> Result<()> {
        self.request("reload").map(|_| ())
    }

    pub fn version(&self) -> Result<String> {
        let v: serde_json::Value = self.json("version")?;
        Ok(v.get("tag")
            .and_then(|t| t.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                v.get("commit")
                    .and_then(|c| c.as_str())
                    .unwrap_or("unknown")
                    .to_string()
            }))
    }

    pub fn monitors(&self) -> Result<Vec<MonitorInfo>> {
        let raw: Vec<RawMonitor> = self.json("monitors")?;
        Ok(raw
            .into_iter()
            .map(|m| MonitorInfo {
                id: m.id,
                name: m.name,
                description: m.description,
                width: m.width,
                height: m.height,
                refresh_rate: m.refresh_rate,
                x: m.x,
                y: m.y,
                scale: m.scale,
                focused: m.focused,
                active_workspace: m.active_workspace.id(),
                active_workspace_name: m.active_workspace.name,
                transform: m.transform,
                dpms: m.dpms,
                disabled: m.disabled,
                available_modes: m.available_modes,
            })
            .collect())
    }

    pub fn workspaces(&self) -> Result<Vec<WorkspaceInfo>> {
        let raw: Vec<RawWorkspace> = self.json("workspaces")?;
        let mut ws: Vec<WorkspaceInfo> = raw
            .into_iter()
            .map(|w| WorkspaceInfo {
                id: ws_id(w.id, &w.name),
                name: w.name,
                monitor: w.monitor,
                windows: w.windows,
                has_fullscreen: w.has_fullscreen,
                last_window_title: w.last_window_title,
            })
            .collect();
        ws.sort_by_key(|w| w.id);
        Ok(ws)
    }

    pub fn active_window(&self) -> Result<Option<ActiveWindow>> {
        let raw = self.request("j/activewindow")?;
        if raw.trim() == "{}" || raw.trim().is_empty() {
            return Ok(None);
        }
        Ok(serde_json::from_str(&raw).ok())
    }

    pub fn binds(&self) -> Result<Vec<Bind>> {
        self.json("binds")
    }

    pub fn layers_namespaces(&self) -> Result<Vec<String>> {
        let v: serde_json::Value = self.json("layers")?;
        let mut out = Vec::new();
        fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
            match v {
                serde_json::Value::Object(map) => {
                    if let Some(ns) = map.get("namespace").and_then(|n| n.as_str()) {
                        out.push(ns.to_string());
                    }
                    for child in map.values() {
                        walk(child, out);
                    }
                }
                serde_json::Value::Array(items) => items.iter().for_each(|i| walk(i, out)),
                _ => {}
            }
        }
        walk(&v, &mut out);
        Ok(out)
    }

    /// Active keyboard layout name (from `devices`).
    pub fn active_layout(&self) -> Result<Option<String>> {
        let v: serde_json::Value = self.json("devices")?;
        Ok(layout_from_devices(&v))
    }
}

/// Virtual keyboards (wtype, which Wispr Flow pastes with; ydotool; on-screen keyboards) bring
/// a one-off keymap that Hyprland reports as "error"; only real layouts count.
pub(crate) fn real_layout(keyboard: &str, layout: &str) -> bool {
    let virtual_kb = keyboard.contains("virtual") || keyboard.contains("wtype");
    !virtual_kb && !layout.is_empty() && !layout.eq_ignore_ascii_case("error")
}

/// The active layout of the main keyboard in a `devices` reply, skipping virtual keyboards
/// (after a paste the main one can be wtype's, whose keymap reads "error").
fn layout_from_devices(v: &serde_json::Value) -> Option<String> {
    let keyboards = v.get("keyboards")?.as_array()?;
    let real: Vec<(bool, &str)> = keyboards
        .iter()
        .filter_map(|k| {
            let name = k.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let layout = k.get("active_keymap").and_then(|s| s.as_str())?;
            let main = k.get("main").and_then(|m| m.as_bool()).unwrap_or(false);
            real_layout(name, layout).then_some((main, layout))
        })
        .collect();
    real.iter()
        .find(|(main, _)| *main)
        .or(real.first())
        .map(|(_, l)| l.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_monitor_json() {
        let raw = r#"[{"id":0,"name":"DP-1","description":"AOC","width":2560,"height":1440,"refreshRate":165.0,"x":0,"y":0,"scale":1.0,"focused":true,"activeWorkspace":{"id":3,"name":"3"},"transform":0,"dpmsStatus":true,"disabled":false,"availableModes":["2560x1440@165.00Hz"]}]"#;
        let parsed: Vec<RawMonitor> = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed[0].active_workspace.id(), 3);
        assert_eq!(parsed[0].available_modes.len(), 1);
    }

    #[test]
    fn parses_client_json() {
        let raw = r#"[{"address":"0x5f1c","mapped":true,"hidden":false,"at":[0,0],"size":[10,10],"workspace":{"id":-98,"name":"special:minimized"},"floating":false,"class":"kitty","title":"fish","fullscreen":1,"focusHistoryID":0}]"#;
        let parsed: Vec<RawClient> = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed[0].workspace.name, MINIMIZED_WORKSPACE);
        assert_eq!(parsed[0].fullscreen, 1);
    }

    /// Hyprland 0.57.2: special workspaces have an `address` and no `id`.
    #[test]
    fn parses_hyprland_0572_json() {
        let clients = r#"[{"address":"0x55acbeb05cb0","mapped":true,"hidden":false,"visible":true,"acceptsInput":true,"at":[553,112],"size":[681,877],"workspace":{"address":"special:minimized","type":"special","name":"special:minimized"},"floating":false,"monitor":0,"class":"org.prismlauncher.PrismLauncher","title":"Prism Launcher 12.0.0","fullscreen":0,"stableId":"18000007"}]"#;
        let parsed: Vec<RawClient> = serde_json::from_str(clients).unwrap();
        assert_eq!(parsed[0].workspace.name, MINIMIZED_WORKSPACE);
        assert!(parsed[0].workspace.id() < 0);
        let ws = r#"[{"address":"1","id":1,"type":"normal","name":"1","monitor":"eDP-1","monitorID":0,"windows":0,"hasfullscreen":false,"lastwindow":"0x0","lastwindowtitle":"","ispersistent":false,"tiledLayout":"dwindle"},{"address":"special:minimized","type":"special","name":"special:minimized","monitor":"eDP-1","monitorID":0,"windows":1,"hasfullscreen":false}]"#;
        let parsed: Vec<RawWorkspace> = serde_json::from_str(ws).unwrap();
        assert_eq!(ws_id(parsed[0].id, &parsed[0].name), 1);
        assert!(ws_id(parsed[1].id, &parsed[1].name) < 0);
    }

    #[test]
    fn layout_skips_virtual_keyboards() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"keyboards":[
                {"name":"at-translated-set-2-keyboard","active_keymap":"English (US)","main":false},
                {"name":"virtual-keyboard","active_keymap":"error","main":true}]}"#,
        )
        .unwrap();
        assert_eq!(layout_from_devices(&v).as_deref(), Some("English (US)"));
        let v: serde_json::Value = serde_json::from_str(
            r#"{"keyboards":[
                {"name":"kb-a","active_keymap":"German","main":false},
                {"name":"kb-b","active_keymap":"French","main":true}]}"#,
        )
        .unwrap();
        assert_eq!(layout_from_devices(&v).as_deref(), Some("French"));
    }

    #[test]
    fn invalid_utf8_reply_still_parses() {
        let dir = std::env::temp_dir().join(format!("hypr-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".socket.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 64];
            let _ = conn.read(&mut buf).unwrap();
            conn.write_all(b"[{\"address\":\"0x1\",\"workspace\":{\"id\":1,\"name\":\"1\"},\"class\":\"wine\",\"title\":\"caf\xe9\"}]")
                .unwrap();
        });
        let sock = HyprSocket { path: path.clone() };
        let clients = sock.clients().unwrap();
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(clients.len(), 1);
        assert!(clients[0].title.starts_with("caf"));
    }
}

/// Lua selector for the window with this address (`0x…` as Hyprland prints it).
fn window_selector(address: &str) -> String {
    let addr = address.trim_start_matches("address:");
    let addr = if addr.starts_with("0x") {
        addr.to_string()
    } else {
        format!("0x{addr}")
    };
    lua_string(&format!("address:{addr}"))
}

/// Quote `s` as a Lua string literal.
pub fn lua_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod lua_tests {
    use super::lua_string;

    #[test]
    fn quotes_shell_commands_for_lua() {
        assert_eq!(lua_string("kitty"), "\"kitty\"");
        assert_eq!(
            lua_string("cd \"/a b\" && echo 'x'\\n"),
            "\"cd \\\"/a b\\\" && echo 'x'\\\\n\""
        );
        assert_eq!(lua_string("a\nb"), "\"a\\nb\"");
    }

    #[test]
    fn window_selectors_use_the_address_prefix() {
        assert_eq!(super::window_selector("0x55aa"), "\"address:0x55aa\"");
        // Event payloads carry the address without 0x.
        assert_eq!(super::window_selector("55aa"), "\"address:0x55aa\"");
    }
}
