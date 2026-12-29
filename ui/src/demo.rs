//! A plausible, fully fake [`ShellState`] for previews: website screenshots, preset gallery
//! thumbnails and CI visual artifacts. Nothing here reads the machine it runs on.

use std::path::PathBuf;

use crate::{
    boot::BootAnimation,
    filesystem::{FilesystemPanel, FsEntry},
    form::{Control, ControlKind, Form},
    layout::Metrics,
    look::Look,
    state::{
        AeBlock, AeRow, AeThreadView, AeUsage, AetherisStatus, AetherisView, DiskDisplay,
        DockItemView, GpuDisplay, LauncherResult, LauncherState, MediaView, NotificationRow,
        NotificationsView, ProcDisplay, ShellState, StatusInfo, SysInfo, TabbedForms, TerminalView,
        TrayView, WorkspaceInfo,
    },
    terminal_model::{Cell, CellStyle, Cursor, CursorShape, TabInfo, TerminalFrame, TerminalLine},
    theme::Theme,
};

const HOME: &str = "/home/edex";

/// Demo state for `look`, `theme` and `metrics`. The caller sets `layout_cfg` (it depends on
/// the preset) and `overlay`.
pub fn state(look: Look, theme: Theme, metrics: Metrics) -> ShellState {
    let mut s = ShellState::new(theme, metrics);
    s.boot = BootAnimation::new(false);
    // Fixed pulse phase: previews are stills.
    s.animations = false;
    s.scanlines = look.scanlines > 0.0;
    s.hostname = "edex".into();
    s.username = "operator".into();
    s.clock = "14:27:09".into();
    s.date = "Thu 17 Dec 2026".into();
    s.hypr_connected = true;
    s.kb_layout = "us".into();
    s.workspaces = (1..=5)
        .map(|id| WorkspaceInfo {
            id,
            name: id.to_string(),
            active: id == 2,
            windows: match id {
                1 => 2,
                2 => 1,
                3 => 3,
                _ => 0,
            },
        })
        .collect();
    s.active_window = Some("eDEX-DE — Brave".into());
    s.sysinfo = sysinfo();
    s.status = status();
    s.media = Some(MediaView {
        player: "spotify".into(),
        title: "Derezzed".into(),
        artist: "Daft Punk".into(),
        playing: true,
        position: Some(64.0),
        length: Some(104.0),
        art: None,
        can_prev: true,
        can_next: true,
        can_toggle: true,
        phone: None,
    });
    s.tray = vec![
        TrayView {
            id: "nm-applet".into(),
            title: "Network".into(),
            needs_attention: false,
            passive: false,
            icon: None,
        },
        TrayView {
            id: "syncthing".into(),
            title: "Syncthing".into(),
            needs_attention: false,
            passive: false,
            icon: None,
        },
    ];
    s.aetheris = AetherisStatus::Idle;
    s.notifications = notifications();
    s.link = link();
    s.terminal = terminal(&s.theme);
    s.filesystem = filesystem();
    s.dock_items = look
        .dock_pinned
        .iter()
        .map(|id| id.as_str())
        .chain(
            ["brave-browser", "kitty", "org.kde.dolphin", "steam"]
                .into_iter()
                .take(if look.dock_pinned.is_empty() { 4 } else { 0 }),
        )
        .enumerate()
        .map(|(i, id)| DockItemView {
            id: id.into(),
            name: dock_name(id),
            icon: None,
            pinned: true,
            windows: (0..[1, 0, 2, 0, 1][i % 5])
                .map(|w| format!("0x{:x}", 0xa000 + i * 16 + w))
                .collect(),
            focused: i == 0,
        })
        .collect();
    s.dock_shown = true;
    s.ae = aetheris();
    s.launcher = launcher();
    s.settings = settings();
    s.look = look;
    s
}

fn aetheris() -> AetherisView {
    let thread = |id: &str,
                  kind: &str,
                  title: &str,
                  state: &str,
                  q: u32,
                  line: &str,
                  live: bool,
                  ago: &str| AeThreadView {
        id: id.into(),
        kind: kind.into(),
        title: title.into(),
        state: state.into(),
        state_word: if state == "background" {
            "waiting".into()
        } else {
            state.into()
        },
        pending_questions: q,
        line: line.into(),
        line_live: live,
        ago: ago.into(),
        has_worker: !state.is_empty() && state != "none",
        ..Default::default()
    };
    let threads = vec![
        thread(
            "main",
            "main",
            "Aetheris",
            "",
            0,
            "Two things left for 4.0.1: the side panels and the laptop test.",
            false,
            "now",
        ),
        thread(
            "project:edex-de",
            "project",
            "edex-de",
            "running",
            0,
            "Bash cargo test --workspace",
            true,
            "now",
        ),
        thread(
            "project:slate",
            "project",
            "Slate Rain",
            "background",
            0,
            "In background · waiting on sleep",
            true,
            "1h",
        ),
        thread(
            "project:lapboard",
            "project",
            "lapboard",
            "idle",
            1,
            "Tests pass; pushing v0.18.0",
            false,
            "3h",
        ),
        thread("group:andrew", "group", "Andrew", "", 0, "", false, ""),
        thread(
            "project:cei",
            "project",
            "cei",
            "suspended",
            0,
            "I've read through the brief.",
            false,
            "1h",
        ),
        thread(
            "project:andrew-aetheris",
            "project",
            "Andrew Aetheris",
            "suspended",
            0,
            "That works, and I've set it up.",
            false,
            "5m",
        ),
    ];
    // The server's status tags, as the web app shows them.
    let mut threads = threads;
    for (th, (tag, tone, kind)) in threads.iter_mut().skip(1).zip([
        ("working", "ok", "working"),
        ("between turns", "info", "between"),
        ("awaiting approval", "info", "awaiting"),
        ("", "", ""),
        ("blocked · paused", "warn", "blocked"),
        ("alert", "danger", "alert"),
    ]) {
        th.tag = tag.into();
        th.tag_tone = tone.into();
        th.tag_kind = kind.into();
    }
    threads[5].shared = "shared with Andrew".into();
    threads[6].shared = "shared with Andrew".into();
    let rows = vec![
        AeRow::Thread { index: 0, depth: 0 },
        AeRow::Label("Projects · 3".into()),
        AeRow::Thread { index: 1, depth: 0 },
        AeRow::Thread { index: 2, depth: 0 },
        AeRow::Thread { index: 3, depth: 0 },
        AeRow::Label("Groups · 1".into()),
        AeRow::Group {
            gid: "andrew".into(),
            name: "Andrew".into(),
            depth: 0,
            collapsed: false,
        },
        AeRow::Thread { index: 5, depth: 1 },
        AeRow::Thread { index: 6, depth: 1 },
    ];
    let blocks = vec![
        AeBlock::User {
            text: "What's still open for the 4.0.1 release?".into(),
            time: "05:50 PM".into(),
            pending: false,
            failed: false,
            sender: None,
            attachments: Vec::new(),
            seen: false,
        },
        AeBlock::TurnLine {
            turn: "t1".into(),
            summary: "Thought for 6 s, ran 3 tool calls".into(),
            foot: String::new(),
            mark: "✓".into(),
            time: "05:50 PM".into(),
            expanded: false,
            failed: false,
            has_steps: true,
        },
        AeBlock::Said {
            who: "AETHERIS".into(),
            time: "05:50 PM".into(),
            text: "Two things: the classic side panels (a worker is on it) and the laptop test.\n\n- **Panels:** branch is green\n- **Laptop:** after the AUR release".into(),
            attachments: Vec::new(),
            streaming: false,
        },
        AeBlock::User {
            text: "Check the edex-de build".into(),
            time: "05:53 PM".into(),
            pending: false,
            failed: false,
            sender: None,
            attachments: Vec::new(),
            seen: true,
        },
        AeBlock::Tool {
            turn: "t2".into(),
            call_id: "c1".into(),
            name: "Bash".into(),
            arg: "cargo test --workspace".into(),
            state: "running".into(),
            preview: Vec::new(),
            more: 0,
            depth: 0,
            selected: false,
        },
        AeBlock::Spinner {
            turn: "t2".into(),
            since: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) - 15.0,
            last_ts: f64::MAX,
            open_tool: true,
            steps: 1,
            label: "Aetheris".into(),
            activity: String::new(),
        },
    ];
    AetherisView {
        paired: true,
        connected: true,
        instance: "https://aetheris.example".into(),
        instance_name: "Aetheris".into(),
        threads,
        rows,
        thread: "main".into(),
        blocks,
        status_line: "connected · 1 working".into(),
        usage: Some(AeUsage {
            used: 0.57,
            pace: 0.6,
            label: "week 57% · resets Sun 7:00 AM".into(),
            lines: Vec::new(),
        }),
        rail_open: true,
        inspector_open: true,
        counts: (1, 1, 1, 2, 1),
        status_counts: vec![
            ("working".into(), 1, "ok".into()),
            ("between turns".into(), 1, "info".into()),
            ("awaiting approval".into(), 1, "info".into()),
            ("blocked".into(), 1, "warn".into()),
            ("alert".into(), 1, "danger".into()),
        ],
        ..Default::default()
    }
}

fn dock_name(id: &str) -> String {
    match id {
        "brave-browser" => "Brave".into(),
        "steam" => "Steam".into(),
        "onlyoffice-desktopeditors" => "ONLYOFFICE".into(),
        "org.kde.dolphin" => "Dolphin".into(),
        "kitty" => "kitty".into(),
        other => other.rsplit('.').next().unwrap_or(other).to_string(),
    }
}

fn sysinfo() -> SysInfo {
    let wave = |n: usize, base: f32, amp: f32, k: f32| -> Vec<f32> {
        (0..n)
            .map(|i| {
                (base + amp * ((i as f32 * k).sin() * 0.6 + (i as f32 * k * 2.7).cos() * 0.4))
                    .max(0.0)
            })
            .collect()
    };
    SysInfo {
        cpu_cores: vec![34.0, 12.0, 58.0, 7.0, 21.0, 80.0, 15.0, 41.0],
        cpu_model: "AMD Ryzen 7 7840U".into(),
        cpu_freq_mhz: 3_800,
        cpu_temp_c: Some(52.0),
        load_avg: [1.42, 1.18, 0.96],
        uptime_secs: 3 * 3600 + 17 * 60,
        kernel: "6.18.2-zen1-1-zen".into(),
        ram_used_kb: 9_400_000,
        ram_total_kb: 32_000_000,
        ram_cached_kb: 6_100_000,
        gpus: vec![GpuDisplay {
            name: "Radeon 780M".into(),
            shared_memory: false,
            busy_pct: Some(18.0),
            vram_used_bytes: Some(1_300_000_000),
            vram_total_bytes: Some(4_294_967_296),
            temp_c: Some(48.0),
            power_w: Some(9.5),
            clock_mhz: Some(1_200),
            shell: true,
        }],
        temps: vec![
            ("Tctl".into(), 52.0),
            ("nvme0".into(), 41.0),
            ("amdgpu".into(), 48.0),
        ],
        swap_used_kb: 120_000,
        swap_total_kb: 8_000_000,
        net_tx_history: wave(60, 40.0, 35.0, 0.31),
        net_rx_history: wave(60, 220.0, 180.0, 0.23),
        net_tx_kbps: 48.0,
        net_rx_kbps: 312.0,
        net_iface: "wlan0".into(),
        net_ip: "192.168.1.42".into(),
        disks: vec![
            DiskDisplay {
                drive: String::new(),
                mounted: true,
                mount: "/".into(),
                used_pct: 0.46,
                used_str: "430G".into(),
                total_str: "931G".into(),
            },
            DiskDisplay {
                drive: String::new(),
                mounted: true,
                mount: "/boot".into(),
                used_pct: 0.22,
                used_str: "220M".into(),
                total_str: "1.0G".into(),
            },
        ],
        processes: [
            (2210, "brave", 12.4, "1.2G"),
            (1876, "Hyprland", 4.1, "310M"),
            (2034, "edex-de", 2.3, "180M"),
            (3301, "kitty", 1.2, "96M"),
            (2899, "spotify", 0.9, "420M"),
            (1503, "pipewire", 0.4, "24M"),
        ]
        .into_iter()
        .map(|(pid, name, cpu, mem)| ProcDisplay {
            pid,
            name: name.into(),
            cpu_pct: cpu,
            mem_str: mem.into(),
        })
        .collect(),
    }
}

fn status() -> StatusInfo {
    StatusInfo {
        volume: Some(45),
        battery_pct: Some(78),
        battery_charging: false,
        tor_mode: "off".into(),
        wifi_ssid: Some("Grid-5G".into()),
        wifi_on: true,
        bluetooth_on: true,
        bluetooth_connected: 1,
        unread_notifications: 3,
        brightness: Some(60),
        power_profile: "balanced".into(),
        ..Default::default()
    }
}

fn notifications() -> NotificationsView {
    let row = |id, app: &str, summary: &str, body: &str, time: &str, urgency| NotificationRow {
        id,
        app: app.into(),
        summary: summary.into(),
        body: body.into(),
        time: time.into(),
        urgency,
        image: None,
    };
    NotificationsView {
        rows: vec![
            row(
                3,
                "Aetheris",
                "Build finished",
                "edex-de 3.5.0 compiled and passed all tests.",
                "14:25",
                1,
            ),
            row(
                2,
                "Calendar",
                "Stand-up in 10 minutes",
                "Grid sync — room 2B",
                "13:50",
                1,
            ),
            row(
                1,
                "Battery",
                "Battery at 20%",
                "Plug in soon or switch to the Minimal look.",
                "09:12",
                2,
            ),
        ],
        selected: 0,
        dnd: false,
        dnd_until: None,
    }
}

fn terminal(theme: &Theme) -> TerminalView {
    let fg = theme.terminal_fg;
    let bg = theme.terminal_bg;
    let p = theme.palette;
    let style = |fg, bold| CellStyle {
        fg,
        bg,
        bold,
        italic: false,
        underline: false,
        strikeout: false,
        dim: false,
    };
    // Each line is a list of (text, colour, bold) runs.
    let script: Vec<Vec<(&str, [f32; 4], bool)>> = vec![
        vec![
            ("operator@edex", p[10], true),
            (" ~ ", p[12], true),
            ("$ ", fg, false),
            ("fastfetch --logo none", fg, false),
        ],
        vec![("OS", p[12], true), (":      Arch Linux x86_64", fg, false)],
        vec![("Kernel", p[12], true), (":  6.18.2-zen1-1-zen", fg, false)],
        vec![("Shell", p[12], true), (":   zsh 5.9", fg, false)],
        vec![
            ("WM", p[12], true),
            (":      Hyprland (eDEX-DE 3.5)", fg, false),
        ],
        vec![
            ("CPU", p[12], true),
            (":     AMD Ryzen 7 7840U (16)", fg, false),
        ],
        vec![
            ("Memory", p[12], true),
            (":  9.0 GiB / 30.5 GiB", fg, false),
        ],
        vec![],
        vec![
            ("operator@edex", p[10], true),
            (" ~ ", p[12], true),
            ("$ ", fg, false),
            ("ls", fg, false),
        ],
        vec![
            ("Documents  ", p[12], true),
            ("Downloads  ", p[12], true),
            ("Music  ", p[12], true),
            ("Pictures  ", p[12], true),
            ("projects  ", p[12], true),
            ("notes.md", fg, false),
        ],
        vec![
            ("operator@edex", p[10], true),
            (" ~ ", p[12], true),
            ("$ ", fg, false),
        ],
    ];
    let lines: Vec<TerminalLine> = script
        .iter()
        .map(|runs| TerminalLine {
            cells: runs
                .iter()
                .flat_map(|(text, color, bold)| {
                    text.chars().map(move |c| Cell {
                        text: c.to_string(),
                        style: style(*color, *bold),
                        wide: false,
                    })
                })
                .collect(),
        })
        .collect();
    let last = lines.len() - 1;
    let cursor_col = lines[last].cells.len();
    TerminalView {
        tabs: vec![
            TabInfo {
                title: "zsh".into(),
                active: true,
                exited: false,
            },
            TabInfo {
                title: "htop".into(),
                active: false,
                exited: false,
            },
        ],
        active: 0,
        frame: TerminalFrame {
            cols: 100,
            rows: 30,
            total_lines: lines.len(),
            lines,
            cursor: Some(Cursor {
                col: cursor_col,
                row: last,
                shape: CursorShape::Block,
            }),
            title: "zsh".into(),
            ..Default::default()
        },
    }
}

fn filesystem() -> FilesystemPanel {
    let entry = |name: &str, is_dir: bool, size: Option<u64>| FsEntry {
        name: name.into(),
        path: PathBuf::from(HOME).join(name),
        is_dir,
        size,
        extension: name.rsplit_once('.').map(|(_, e)| e.to_string()),
        is_hidden: false,
        is_symlink: false,
    };
    FilesystemPanel {
        cwd: PathBuf::from(HOME),
        entries: vec![
            entry("Documents", true, None),
            entry("Downloads", true, None),
            entry("Music", true, None),
            entry("Pictures", true, None),
            entry("projects", true, None),
            entry("Videos", true, None),
            entry("notes.md", false, Some(4_812)),
            entry("todo.txt", false, Some(612)),
            entry("wallpaper.png", false, Some(2_340_118)),
        ],
        selected: 0,
        scroll_offset: 0,
        marked: Default::default(),
        drop_target: None,
        menu: None,
        show_dotfiles: false,
        max_visible: 30,
        view_rows: Default::default(),
        error: None,
    }
}

fn launcher() -> LauncherState {
    let app = |title: &str, subtitle: &str, detail: &str| LauncherResult {
        title: title.into(),
        subtitle: Some(subtitle.into()),
        badge: "APP".into(),
        detail: Some(detail.into()),
        icon: None,
    };
    LauncherState {
        query: "b".into(),
        caret: 1,
        anchor: None,
        results: vec![
            app("Brave", "Browse the web", "Network"),
            app("Btop", "Resource monitor", "System"),
            app("Blender", "3D creation suite", "Graphics"),
            app("Bluetooth", "Pair devices", "Settings"),
            LauncherResult {
                title: "b = 0x62".into(),
                subtitle: None,
                badge: "CALC".into(),
                detail: None,
                icon: None,
            },
        ],
        selected: 0,
        scroll: 0,
        hint: "↑↓ select · Enter launch · Ctrl+Enter in terminal".into(),
    }
}

fn settings() -> TabbedForms {
    let c = |id, label: &str, kind| Control::new(id, label, kind);
    let slider = |value, min, max, step, unit: &str| ControlKind::Slider {
        value,
        min,
        max,
        step,
        unit: unit.into(),
    };
    let form = Form::default()
        .section(
            "Theme",
            vec![
                c(
                    1,
                    "Theme",
                    ControlKind::Choice {
                        options: ["tron", "amber", "nord", "matrix"]
                            .map(String::from)
                            .to_vec(),
                        selected: 0,
                    },
                ),
                c(
                    2,
                    "Font family",
                    ControlKind::Text {
                        value: "JetBrainsMono Nerd Font".into(),
                        secret: false,
                        placeholder: String::new(),
                    },
                ),
                c(3, "UI font size", slider(14.0, 8.0, 32.0, 1.0, " px")),
                c(4, "Border glow", slider(50.0, 0.0, 100.0, 10.0, "%")),
                c(5, "Scanlines", ControlKind::Toggle(true)),
                c(6, "Animations", ControlKind::Toggle(true)),
                c(7, "Boot animation", ControlKind::Toggle(false)),
            ],
        )
        .section(
            "Layout",
            vec![
                c(
                    8,
                    "On-screen keyboard (touchscreens)",
                    ControlKind::Toggle(false),
                ),
                c(9, "File panel width", slider(20.0, 8.0, 50.0, 1.0, "%")),
                c(10, "System panel start", slider(78.0, 50.0, 95.0, 1.0, "%")),
            ],
        );
    TabbedForms {
        tabs: [
            "Appearance",
            "Display",
            "Input",
            "Audio",
            "Network",
            "Bluetooth",
            "Power",
            "Security",
            "Users",
            "Notifications",
            "Services",
            "Window Manager",
            "Terminal",
            "About",
        ]
        .map(String::from)
        .to_vec(),
        active: 0,
        form,
        form_state: Default::default(),
        title: "SETTINGS".into(),
        status: None,
    }
}

/// eDEX Link: a phone paired over Wi-Fi, texts, a transfer and mirrored notifications.
fn link() -> crate::state::LinkView {
    use crate::state::*;
    let conv = |id: &str, name: &str, snippet: &str, unread: u32| LinkConversation {
        id: id.into(),
        name: name.into(),
        snippet: snippet.into(),
        time: 1_766_000_000_000,
        unread,
        rcs: true,
    };
    let msg = |id: &str, text: &str, from_me: bool, min: i64| LinkMessage {
        id: id.into(),
        text: text.into(),
        from_me,
        time: 1_766_000_000_000 + min * 60_000,
        ..Default::default()
    };
    let mut photo = msg("4", "", false, 4);
    photo.attachments = vec![LinkAttachment {
        id: "a1".into(),
        name: "grid-schematic.pdf".into(),
        mime: "application/pdf".into(),
        size: 482_000,
        path: Some("/tmp/grid-schematic.pdf".into()),
    }];
    LinkView {
        enabled: true,
        daemon: true,
        paired: Some("Pixel 9".into()),
        link: Some("lan".into()),
        battery: Some((64, false)),
        texts_paired: true,
        texts_connected: true,
        conversations: vec![
            conv("1", "Quorra", "see you at the arcade", 2),
            conv("2", "Alan Bradley", "Tron is running", 0),
            conv("3", "Ram", "ok", 0),
        ],
        selected: Some(0),
        messages: vec![
            msg("1", "are you on the grid tonight?", false, 0),
            msg("2", "yes, after the build finishes", true, 1),
            msg("3", "bring the schematic", false, 3),
            photo,
            msg("5", "see you at the arcade", false, 6),
        ],
        more: true,
        device: Some(LinkDevice {
            network: "wifi".into(),
            signal: 3,
            carrier: "Encom Mobile".into(),
            dnd: false,
            ringer: "normal".into(),
        }),
        bt_adapter: Some(true),
        transfers: vec![LinkTransfer {
            xfer_id: "x1".into(),
            name: "lightcycle.mp4".into(),
            size: 40_000_000,
            done: 15_000_000,
            incoming: false,
            state: "active".into(),
            path: None,
        }],
        notifs: vec![
            LinkNotif {
                key: "n1".into(),
                pkg: "org.signal".into(),
                app: "Signal".into(),
                title: "Kevin Flynn".into(),
                text: "The grid. A digital frontier.".into(),
                time: 1_766_000_000_000,
                icon: None,
                actions: vec![
                    LinkNotifAction {
                        id: "reply".into(),
                        title: "Reply".into(),
                        input: true,
                    },
                    LinkNotifAction {
                        id: "read".into(),
                        title: "Mark read".into(),
                        input: false,
                    },
                ],
            },
            LinkNotif {
                key: "n2".into(),
                pkg: "com.google.android.calendar".into(),
                app: "Calendar".into(),
                title: "Encom board meeting".into(),
                text: "in 15 minutes".into(),
                time: 1_766_000_000_000,
                icon: None,
                actions: vec![],
            },
        ],
        ..Default::default()
    }
}
