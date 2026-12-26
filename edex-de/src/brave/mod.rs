//! Brave (Chromium) follows the eDEX theme.
//!
//! * **eDEX Theme**: a static Chromium theme extension generated from the active eDEX theme
//!   (frame, toolbar, tabs, omnibox, new-tab colours), packed as a CRX3 with a per-user key and
//!   installed through Brave's per-profile `External Extensions/<id>.json`. Chromium has no
//!   runtime theme API, so a changed theme is a new CRX version, which Brave installs at its
//!   next start.
//! * **eDEX for Brave** (`share/brave/extension`): an MV3 new-tab page whose colours and fonts
//!   come live from the native messaging host `edex-de brave-host`; installed the same way.
//! * Optional root bridge ([`policy`]): the accent as Brave's `BrowserThemeColor` policy, which
//!   applies live but overrides the theme extension and marks the browser as managed.
//!
//! The shell keeps everything current ([`sync`]); `edex-de brave-setup` turns the extension
//! installs on for the current user.

pub mod crx;
pub mod native;
pub mod policy;

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use ui::{geometry::Color, Theme};

/// Native messaging host name (`chrome.runtime.connectNative`).
pub const HOST_NAME: &str = "com.edex_os.edex_de";
/// Id of the new-tab extension when loaded unpacked (from the `key` in its manifest.json).
pub const UNPACKED_ID: &str = "ddmioiklcmdebecbglfgcggimkecipma";
/// Bumped when the theme JSON changes shape.
pub const PROTOCOL: u32 = 1;

/// The theme as the new-tab page sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeInfo {
    #[serde(rename = "type")]
    pub kind: String,
    pub protocol: u32,
    pub name: String,
    pub accent: String,
    pub background: String,
    pub panel: String,
    pub border: String,
    pub text: String,
    pub text_secondary: String,
    pub error: String,
    pub ui_font: String,
    pub mono_font: String,
}

fn hex(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

impl ThemeInfo {
    pub fn from_theme(t: &Theme, ui_font: &str, mono_font: &str) -> ThemeInfo {
        let font = |f: &str| {
            if f.trim().is_empty() {
                "JetBrainsMono Nerd Font".to_string()
            } else {
                f.trim().to_string()
            }
        };
        ThemeInfo {
            kind: "theme".into(),
            protocol: PROTOCOL,
            name: t.name.clone(),
            accent: hex(t.accent),
            background: hex(t.background),
            panel: hex(t.panel_bg),
            border: hex(t.border),
            text: hex(t.text_primary),
            text_secondary: hex(t.text_secondary),
            error: hex(t.error),
            ui_font: font(ui_font),
            mono_font: font(mono_font),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

// ─── Paths ──────────────────────────────────────────────────────────────────

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
}

/// Where the live theme is published for the native host.
pub fn state_file() -> PathBuf {
    settings::paths::state_dir().join("brave-theme.json")
}

/// Per-user keys, packed CRXs and the setup record.
pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("edex-de/brave")
}

/// The unpacked new-tab extension shipped with the package.
pub fn extension_source() -> PathBuf {
    settings::paths::system_share_dir().join("brave/extension")
}

/// Brave user data directories that exist (`~/.config/BraveSoftware/*`: Brave-Browser,
/// Brave-Browser-Beta/-Nightly, Brave-Origin, …).
pub fn brave_dirs() -> Vec<PathBuf> {
    let root = xdg("XDG_CONFIG_HOME", ".config").join("BraveSoftware");
    let mut out: Vec<PathBuf> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("Brave-"))
        })
        .collect();
    out.sort();
    out
}

/// The binary Brave should start as the host (the running one; survives package upgrades).
fn host_exe() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/usr/bin/edex-de"));
    let s = exe.to_string_lossy();
    match s.strip_suffix(" (deleted)") {
        Some(p) => PathBuf::from(p),
        None => exe,
    }
}

/// Write `contents` atomically unless the file already holds exactly that.
fn write_if_changed(path: &Path, contents: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".edex-tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

// ─── Theme from the config (no shell running) ───────────────────────────────

/// The theme the shell would use, from the config and the active preset (the wallpaper accent
/// is only known to a running shell, which publishes it in [`state_file`]).
pub fn info_from_config(config_path: &Path) -> ThemeInfo {
    let mut config = settings::load(config_path);
    config.sanitize();
    let preset =
        settings::preset::PresetStore::default().resolve_or_default(&config.appearance.preset);
    config.apply_preset(&preset);
    let theme = crate::app::load_all_themes()
        .get(&config.appearance.theme)
        .cloned()
        .unwrap_or_else(ui::theme::builtin_edex);
    let theme = match ui::geometry::parse_color(&preset.palette.accent) {
        Some(a) => theme.with_accent(a),
        None => theme,
    };
    ThemeInfo::from_theme(
        &theme,
        &preset.typography.ui_font,
        &preset.typography.mono_font,
    )
}

/// The current theme: what the shell published, else computed from the config.
pub fn current_info() -> ThemeInfo {
    std::fs::read(state_file())
        .ok()
        .and_then(|b| serde_json::from_slice::<ThemeInfo>(&b).ok())
        .filter(|i| i.protocol == PROTOCOL)
        .unwrap_or_else(|| info_from_config(&settings::config_path()))
}

// ─── Native messaging host ──────────────────────────────────────────────────

/// Answer one request from the extension.
pub fn handle_request(
    msg: &serde_json::Value,
    info: impl FnOnce() -> ThemeInfo,
) -> serde_json::Value {
    match msg.get("cmd").and_then(|c| c.as_str()) {
        Some("theme") | Some("watch") => info().to_json(),
        Some("ping") => serde_json::json!({
            "type": "pong",
            "protocol": PROTOCOL,
            "version": env!("CARGO_PKG_VERSION"),
        }),
        other => serde_json::json!({
            "type": "error",
            "error": format!("unknown command {other:?}"),
        }),
    }
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// `edex-de brave-host`: serve the theme over stdin/stdout until the browser closes the port.
/// `{"cmd":"theme"}` answers once; `{"cmd":"watch"}` also pushes every later change.
pub fn host_main() -> i32 {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let send = |out: &Arc<Mutex<std::io::Stdout>>, v: &serde_json::Value| {
        let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
        native::write_message(&mut *o, v)
    };
    let mut stdin = std::io::stdin().lock();
    let mut watching = false;
    loop {
        let msg = match native::read_message(&mut stdin) {
            Ok(Some(m)) => m,
            Ok(None) => return 0,
            Err(e) => {
                eprintln!("edex-de brave-host: {e}");
                return 1;
            }
        };
        let reply = handle_request(&msg, current_info);
        if send(&out, &reply).is_err() {
            return 0;
        }
        if msg.get("cmd").and_then(|c| c.as_str()) == Some("watch") && !watching {
            watching = true;
            let out = out.clone();
            let mut last = reply;
            std::thread::spawn(move || {
                let files = [state_file(), settings::config_path()];
                let stamp = || files.iter().map(|f| mtime(f)).collect::<Vec<_>>();
                let mut seen = stamp();
                loop {
                    std::thread::sleep(Duration::from_millis(1000));
                    let now = stamp();
                    if now == seen {
                        continue;
                    }
                    seen = now;
                    let v = current_info().to_json();
                    if v != last {
                        if send(&out, &v).is_err() {
                            std::process::exit(0);
                        }
                        last = v;
                    }
                }
            });
        }
    }
}

/// The host manifest Brave reads from `<user data dir>/NativeMessagingHosts/`.
pub fn host_manifest(exe: &Path, ids: &[String]) -> String {
    let origins: Vec<String> = ids
        .iter()
        .map(|id| format!("chrome-extension://{id}/"))
        .collect();
    let v = serde_json::json!({
        "name": HOST_NAME,
        "description": "eDEX-DE theme for the eDEX for Brave new tab page",
        "path": exe,
        "type": "stdio",
        "allowed_origins": origins,
    });
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

// ─── The generated theme extension ──────────────────────────────────────────

fn rgb(hex: &str) -> [u8; 3] {
    let c = ui::geometry::parse_color(hex).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [b(c[0]), b(c[1]), b(c[2])]
}

fn mix3(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

/// Chromium theme colours for the eDEX look (everything but the version).
pub fn theme_colors(info: &ThemeInfo) -> serde_json::Value {
    let bg = rgb(&info.background);
    let panel = rgb(&info.panel);
    let accent = rgb(&info.accent);
    let text = rgb(&info.text);
    let text2 = rgb(&info.text_secondary);
    let incognito = mix3(bg, accent, 0.12);
    serde_json::json!({
        "frame": bg,
        "frame_inactive": bg,
        "frame_incognito": incognito,
        "frame_incognito_inactive": incognito,
        "toolbar": panel,
        "toolbar_text": text,
        "toolbar_button_icon": accent,
        "tab_text": text,
        "tab_background_text": text2,
        "tab_background_text_inactive": text2,
        "tab_background_text_incognito": text2,
        "bookmark_text": text2,
        "omnibox_background": mix3(bg, panel, 0.5),
        "omnibox_text": text,
        "ntp_background": bg,
        "ntp_text": text,
        "ntp_link": accent,
        "ntp_header": accent,
        "button_background": [0, 0, 0, 0],
    })
}

/// manifest.json of the theme extension.
pub fn theme_manifest(info: &ThemeInfo, version: &str) -> String {
    let v = serde_json::json!({
        "manifest_version": 3,
        "name": "eDEX Theme",
        "version": version,
        "description": format!("Generated by eDEX-DE from the '{}' theme ({}).", info.name, info.accent),
        "theme": { "colors": theme_colors(info) },
    });
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

/// A version that only grows: `1.<unix secs / 65536>.<unix secs % 65536>`.
pub fn time_version(now: SystemTime) -> String {
    let t = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("1.{}.{}", t >> 16, t & 0xffff)
}

fn parse_version(v: &str) -> Option<Vec<u32>> {
    v.trim().split('.').map(|p| p.parse().ok()).collect()
}

/// [`time_version`], or one past `old` when that is not newer (several changes in a second).
pub fn next_version(old: Option<&str>, now: SystemTime) -> String {
    let new = time_version(now);
    let Some(old) = old.and_then(parse_version) else {
        return new;
    };
    if parse_version(&new).is_some_and(|n| n > old) {
        return new;
    }
    let mut v = old;
    let n = v.len();
    match v.last_mut() {
        Some(last) if n == 4 && *last < 65535 => *last += 1,
        _ if n < 4 => v.push(1),
        _ => return new,
    }
    v.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
}

// ─── Install ────────────────────────────────────────────────────────────────

/// What `brave-setup` recorded: the user data dirs it installed into.
#[derive(Debug, Default, Serialize, Deserialize)]
struct SetupRecord {
    dirs: Vec<PathBuf>,
}

fn record_path() -> PathBuf {
    data_dir().join("setup.json")
}

fn load_record() -> Option<SetupRecord> {
    serde_json::from_slice(&std::fs::read(record_path()).ok()?).ok()
}

/// A packed extension ready for `External Extensions`.
#[derive(Debug, Clone)]
pub struct Packed {
    pub id: String,
    pub version: String,
    pub crx: PathBuf,
}

/// Pack the theme extension when the colours changed (or it was never packed).
fn build_theme(data: &Path, info: &ThemeInfo) -> Result<Packed> {
    let key = crx::Key::load_or_create(&data.join("keys/theme.der"))?;
    let id = crx::extension_id(&key.public_der()?);
    let crx_path = data.join("edex-theme.crx");
    let colors_path = data.join("theme-colors.json");
    let version_path = data.join("theme-version");
    let colors = serde_json::to_string(&theme_colors(info))? + &info.name;
    let old_version = std::fs::read_to_string(&version_path).ok();
    if let Some(v) = old_version.as_deref().map(str::trim) {
        if crx_path.exists()
            && std::fs::read_to_string(&colors_path).ok().as_deref() == Some(&colors)
        {
            return Ok(Packed {
                id,
                version: v.to_string(),
                crx: crx_path,
            });
        }
    }
    let version = next_version(old_version.as_deref(), SystemTime::now());
    let manifest = theme_manifest(info, &version);
    let bytes = crx::pack(&key, &[("manifest.json".into(), manifest.into_bytes())])?;
    write_if_changed(&crx_path, &bytes)?;
    write_if_changed(&version_path, version.as_bytes())?;
    write_if_changed(&colors_path, colors.as_bytes())?;
    Ok(Packed {
        id,
        version,
        crx: crx_path,
    })
}

/// Pack the new-tab extension from `src` with the per-user key (its id differs from the
/// unpacked one, which is fine: the host allows both).
fn build_newtab(data: &Path, src: &Path) -> Result<Packed> {
    let key = crx::Key::load_or_create(&data.join("keys/newtab.der"))?;
    let public = key.public_der()?;
    let id = crx::extension_id(&public);
    let mut files = crx::read_tree(src)?;
    let manifest = files
        .iter_mut()
        .find(|(n, _)| n == "manifest.json")
        .ok_or_else(|| anyhow!("{} has no manifest.json", src.display()))?;
    let mut m: serde_json::Value =
        serde_json::from_slice(&manifest.1).context("new tab manifest.json")?;
    let version = m
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("manifest.json has no version"))?
        .to_string();
    use base64::Engine;
    m["key"] = base64::engine::general_purpose::STANDARD
        .encode(&public)
        .into();
    manifest.1 = serde_json::to_vec_pretty(&m)?;
    let crx_path = data.join("edex-newtab.crx");
    let stamp_path = data.join("newtab-source");
    let stamp = format!("{version}\n{}", src.display());
    if !(crx_path.exists() && std::fs::read_to_string(&stamp_path).ok() == Some(stamp.clone())) {
        let bytes = crx::pack(&key, &files)?;
        write_if_changed(&crx_path, &bytes)?;
        write_if_changed(&stamp_path, stamp.as_bytes())?;
    }
    Ok(Packed {
        id,
        version,
        crx: crx_path,
    })
}

/// `External Extensions/<id>.json`.
pub fn external_json(p: &Packed) -> String {
    serde_json::json!({
        "external_crx": p.crx,
        "external_version": p.version,
    })
    .to_string()
        + "\n"
}

fn host_ids(newtab: Option<&Packed>) -> Vec<String> {
    let mut ids = vec![UNPACKED_ID.to_string()];
    if let Some(p) = newtab {
        ids.push(p.id.clone());
    }
    ids
}

/// The per-user new-tab id, when `brave-setup` created its key.
fn installed_newtab_id(data: &Path) -> Option<String> {
    let der = std::fs::read(data.join("keys/newtab.der")).ok()?;
    let key = crx::Key::from_pkcs8(&der).ok()?;
    Some(crx::extension_id(&key.public_der().ok()?))
}

fn write_host_manifest(dir: &Path, exe: &Path, ids: &[String]) -> std::io::Result<bool> {
    write_if_changed(
        &dir.join("NativeMessagingHosts")
            .join(format!("{HOST_NAME}.json")),
        host_manifest(exe, ids).as_bytes(),
    )
}

pub struct SetupOptions {
    /// Brave user data dirs; empty = every existing `~/.config/BraveSoftware/Brave-*`.
    pub dirs: Vec<PathBuf>,
    pub extension_dir: PathBuf,
    pub remove: bool,
}

/// `edex-de brave-setup`: install (or remove) the theme and new-tab extensions and the native
/// host for the current user. Idempotent; returns a report.
pub fn setup(opts: &SetupOptions, info: &ThemeInfo) -> Result<Vec<String>> {
    let data = data_dir();
    let mut dirs = opts.dirs.clone();
    if dirs.is_empty() {
        dirs = brave_dirs();
    }
    if opts.remove {
        let mut dirs = dirs;
        if let Some(r) = load_record() {
            dirs.extend(r.dirs);
        }
        dirs.sort();
        dirs.dedup();
        let mut ids = Vec::new();
        for k in ["theme", "newtab"] {
            if let Some(key) = std::fs::read(data.join(format!("keys/{k}.der")))
                .ok()
                .and_then(|d| crx::Key::from_pkcs8(&d).ok())
            {
                ids.push(crx::extension_id(&key.public_der()?));
            }
        }
        let mut report = Vec::new();
        for dir in &dirs {
            for id in &ids {
                let f = dir.join("External Extensions").join(format!("{id}.json"));
                if std::fs::remove_file(&f).is_ok() {
                    report.push(format!("removed {}", f.display()));
                }
            }
            let host = dir
                .join("NativeMessagingHosts")
                .join(format!("{HOST_NAME}.json"));
            if std::fs::remove_file(&host).is_ok() {
                report.push(format!("removed {}", host.display()));
            }
        }
        let _ = std::fs::remove_file(record_path());
        report.push("Brave removes the extensions at its next start.".into());
        return Ok(report);
    }
    if dirs.is_empty() {
        bail!("no Brave profile found under ~/.config/BraveSoftware; start Brave once or pass --user-data-dir");
    }
    let theme = build_theme(&data, info)?;
    let newtab = build_newtab(&data, &opts.extension_dir)?;
    let exe = host_exe();
    let ids = host_ids(Some(&newtab));
    let mut report = vec![
        format!("eDEX Theme {} ({})", theme.id, theme.version),
        format!("eDEX for Brave {} ({})", newtab.id, newtab.version),
    ];
    for dir in &dirs {
        let ext = dir.join("External Extensions");
        for p in [&theme, &newtab] {
            write_if_changed(
                &ext.join(format!("{}.json", p.id)),
                external_json(p).as_bytes(),
            )
            .with_context(|| ext.display().to_string())?;
        }
        write_host_manifest(dir, &exe, &ids)?;
        report.push(format!("installed into {}", dir.display()));
    }
    let mut record = load_record().unwrap_or_default();
    record.dirs.extend(dirs);
    record.dirs.sort();
    record.dirs.dedup();
    write_if_changed(&record_path(), &serde_json::to_vec_pretty(&record)?)?;
    publish(info);
    report.push("Restart Brave to install or update the extensions.".into());
    Ok(report)
}

// ─── Shell side ─────────────────────────────────────────────────────────────

/// Publish the theme for the host and the policy bridge (cheap; no packing).
fn publish(info: &ThemeInfo) {
    if let Ok(body) = serde_json::to_vec_pretty(info) {
        if let Err(e) = write_if_changed(&state_file(), &body) {
            tracing::debug!("brave theme state: {e}");
        }
    }
    publish_accent(Path::new(policy::ACCENT_FILE), &info.accent);
}

/// Write the accent for the root policy bridge when the package created its file.
fn publish_accent(path: &Path, accent: &str) {
    let Some(accent) = policy::validate_accent(accent) else {
        return;
    };
    let line = format!("{accent}\n");
    match std::fs::read_to_string(path) {
        Ok(cur) if cur == line => {}
        Ok(_) => {
            // The directory is root's: rewrite in place (the file is 0666).
            let res = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(path)
                .and_then(|mut f| f.write_all(line.as_bytes()));
            if let Err(e) = res {
                tracing::debug!("{}: {e}", path.display());
            }
        }
        Err(_) => {}
    }
}

/// The newest value handed to a background worker, and a lock that runs those workers one at
/// a time.
struct Latest<T> {
    value: Mutex<Option<T>>,
    work: Mutex<()>,
}

impl<T: PartialEq + Clone> Latest<T> {
    const fn new() -> Self {
        Latest {
            value: Mutex::new(None),
            work: Mutex::new(()),
        }
    }

    /// Record `v` as the newest; false when it already was (nothing to do).
    fn set(&self, v: &T) -> bool {
        let mut cur = self.value.lock().unwrap_or_else(|e| e.into_inner());
        if cur.as_ref() == Some(v) {
            return false;
        }
        *cur = Some(v.clone());
        true
    }

    /// Wait for the previous worker, then hold the work lock if `v` is still the newest
    /// (`None`: a newer value came in, whose worker does the job).
    fn work(&self, v: &T) -> Option<std::sync::MutexGuard<'_, ()>> {
        let guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let cur = self.value.lock().unwrap_or_else(|e| e.into_inner());
        (cur.as_ref() == Some(v)).then_some(guard)
    }
}

/// Called whenever the shell's theme may have changed: publish it, keep the host manifests
/// current and, after `brave-setup`, repack the theme extension for Brave's next start.
pub fn sync(info: ThemeInfo) {
    static LATEST: Latest<ThemeInfo> = Latest::new();
    if !LATEST.set(&info) {
        return;
    }
    std::thread::spawn(move || {
        // One worker at a time, and only for the newest theme: an older worker finishing last
        // would otherwise leave Brave (and the new-tab page) on the previous theme.
        let Some(_work) = LATEST.work(&info) else {
            return;
        };
        publish(&info);
        let data = data_dir();
        let record = load_record();
        let exe = host_exe();
        let mut dirs = brave_dirs();
        if let Some(r) = &record {
            dirs.extend(r.dirs.iter().cloned());
            dirs.sort();
            dirs.dedup();
        }
        let mut ids = vec![UNPACKED_ID.to_string()];
        ids.extend(installed_newtab_id(&data));
        for dir in &dirs {
            if let Err(e) = write_host_manifest(dir, &exe, &ids) {
                tracing::debug!("brave host manifest in {}: {e}", dir.display());
            }
        }
        let Some(record) = record else {
            return;
        };
        let mut packed = Vec::new();
        match build_theme(&data, &info) {
            Ok(p) => packed.push(p),
            Err(e) => tracing::warn!("packing the eDEX Brave theme: {e:#}"),
        }
        match build_newtab(&data, &extension_source()) {
            Ok(p) => packed.push(p),
            Err(e) => tracing::debug!("packing the eDEX new tab: {e:#}"),
        }
        for dir in &record.dirs {
            for p in &packed {
                let f = dir
                    .join("External Extensions")
                    .join(format!("{}.json", p.id));
                if let Err(e) = write_if_changed(&f, external_json(p).as_bytes()) {
                    tracing::debug!("{}: {e}", f.display());
                }
            }
        }
        tracing::info!(accent = %info.accent, "Brave theme updated (applies at Brave's next start)");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> ThemeInfo {
        let t = ui::theme::builtin_edex().with_accent([1.0, 0.0, 2.0 / 3.0, 1.0]);
        ThemeInfo::from_theme(&t, "Inter", "")
    }

    #[test]
    fn theme_json_carries_colours_and_fonts() {
        let i = info();
        let v = i.to_json();
        assert_eq!(v["type"], "theme");
        assert_eq!(v["protocol"], PROTOCOL);
        assert_eq!(v["name"], "edex");
        assert_eq!(v["accent"], "#ff00aa");
        assert_eq!(v["border"], "#ff00aa");
        assert_eq!(v["background"], "#070907");
        assert_eq!(v["panel"], "#0d100d");
        assert_eq!(v["text"], "#e3e8e6");
        assert_eq!(v["ui_font"], "Inter");
        assert_eq!(v["mono_font"], "JetBrainsMono Nerd Font");
        for k in [
            "accent",
            "background",
            "panel",
            "text",
            "text_secondary",
            "error",
        ] {
            assert!(
                policy::validate_accent(v[k].as_str().unwrap()).is_some(),
                "{k}"
            );
        }
        let back: ThemeInfo = serde_json::from_value(v).unwrap();
        assert_eq!(back, i);
    }

    #[test]
    fn host_answers_requests() {
        let v = handle_request(&serde_json::json!({"cmd": "theme"}), info);
        assert_eq!(v["accent"], "#ff00aa");
        let v = handle_request(&serde_json::json!({"cmd": "ping"}), info);
        assert_eq!(v["type"], "pong");
        let v = handle_request(&serde_json::json!({"cmd": "rm -rf"}), info);
        assert_eq!(v["type"], "error");
    }

    #[test]
    fn host_manifest_allows_only_our_extensions() {
        let m = host_manifest(
            Path::new("/usr/bin/edex-de"),
            &[
                UNPACKED_ID.to_string(),
                "abcdefghijklmnopabcdefghijklmnop".into(),
            ],
        );
        let v: serde_json::Value = serde_json::from_str(&m).unwrap();
        assert_eq!(v["name"], HOST_NAME);
        assert_eq!(v["type"], "stdio");
        assert_eq!(v["path"], "/usr/bin/edex-de");
        assert_eq!(
            v["allowed_origins"][0],
            format!("chrome-extension://{UNPACKED_ID}/")
        );
        assert_eq!(v["allowed_origins"].as_array().unwrap().len(), 2);
        // Chromium requires lowercase alphanumerics, dots and underscores.
        assert!(HOST_NAME
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_'));
    }

    #[test]
    fn theme_manifest_uses_the_accent() {
        let m: serde_json::Value = serde_json::from_str(&theme_manifest(&info(), "1.2.3")).unwrap();
        assert_eq!(m["manifest_version"], 3);
        assert_eq!(m["version"], "1.2.3");
        let c = &m["theme"]["colors"];
        assert_eq!(c["toolbar_button_icon"], serde_json::json!([255, 0, 170]));
        assert_eq!(c["frame"], serde_json::json!([7, 9, 7]));
        assert_eq!(c["toolbar"], serde_json::json!([13, 16, 13]));
    }

    #[test]
    fn versions_grow() {
        let a = time_version(SystemTime::UNIX_EPOCH + Duration::from_secs(1_797_000_000));
        let b = time_version(SystemTime::UNIX_EPOCH + Duration::from_secs(1_797_000_001));
        let parse = |s: &str| {
            s.split('.')
                .map(|p| p.parse::<u32>().unwrap())
                .collect::<Vec<_>>()
        };
        assert!(parse(&b) > parse(&a));
        assert!(parse(&a).iter().all(|&n| n <= 65535));
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_797_000_000);
        let v1 = next_version(None, now);
        let v2 = next_version(Some(&v1), now);
        let v3 = next_version(Some(&v2), now);
        assert!(
            parse(&v2) > parse(&v1) && parse(&v3) > parse(&v2),
            "{v1} {v2} {v3}"
        );
    }

    #[test]
    fn packs_theme_and_newtab() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let t1 = build_theme(&data, &info()).unwrap();
        let t2 = build_theme(&data, &info()).unwrap();
        assert_eq!(t1.version, t2.version, "unchanged theme is not repacked");
        assert_eq!(t1.id.len(), 32);
        let mut other = info();
        other.accent = "#00d4ff".into();
        let t3 = build_theme(&data, &other).unwrap();
        assert_ne!(t3.version, t1.version);
        assert_eq!(t3.id, t1.id);
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../share/brave/extension");
        let n = build_newtab(&data, &src).unwrap();
        assert_ne!(n.id, t1.id);
        assert_eq!(n.version, "4.1.0");
        let ext: serde_json::Value = serde_json::from_str(&external_json(&n)).unwrap();
        assert_eq!(ext["external_version"], "4.1.0");
        assert!(ext["external_crx"]
            .as_str()
            .unwrap()
            .ends_with("edex-newtab.crx"));
    }

    #[test]
    fn only_the_newest_theme_is_worked_on() {
        let l: Latest<u32> = Latest::new();
        assert!(l.set(&1));
        assert!(!l.set(&1), "unchanged: no worker");
        // Theme 2 arrives while the worker for 1 has not started yet: 1 is skipped.
        assert!(l.set(&2));
        assert!(l.work(&1).is_none());
        let g = l.work(&2).expect("newest runs");
        drop(g);
        // A worker that started (holds the lock) keeps it; the next one waits, then runs.
        let g = l.work(&2).unwrap();
        assert!(l.set(&3));
        let t = std::thread::scope(|s| {
            let h = s.spawn(|| l.work(&3).is_some());
            std::thread::sleep(Duration::from_millis(20));
            drop(g);
            h.join().unwrap()
        });
        assert!(t);
    }

    #[test]
    fn accent_file_is_only_rewritten_when_present() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("brave-accent");
        publish_accent(&f, "#00d4ff");
        assert!(!f.exists());
        std::fs::write(&f, "#000000\n").unwrap();
        publish_accent(&f, "#00D4FF");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "#00d4ff\n");
        publish_accent(&f, "not a colour");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "#00d4ff\n");
    }
}
