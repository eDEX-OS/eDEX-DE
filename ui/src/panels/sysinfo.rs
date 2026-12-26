//! System information dashboard.

use crate::{
    geometry::{with_alpha, Rect},
    hit::{HitTarget, PanelItem},
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

/// Height of the meters in the System panel.
const BAR_H: f32 = 8.0;

/// Where a section sits in the widget list and whether its header can be edited.
#[derive(Clone, Copy)]
struct Header {
    index: usize,
    editable: bool,
    editing: bool,
}

/// Draw a section header and return the body rect of `height`; advances `rect` past it.
fn section(ctx: &mut Ctx, rect: &mut Rect, hdr: Header, title: &str, height: f32) -> Option<Rect> {
    let line = ctx.line();
    if height + line + 6.0 > rect.h {
        return None;
    }
    let t = ctx.theme;
    let head = Rect::new(rect.x, rect.y, rect.w, line);
    let s = ctx.small();
    if hdr.editing {
        ctx.scene.fill(head, with_alpha(t.border, 0.16));
    }
    ctx.scene.text_bold(head, s, t.border, Align::Left, title);
    ctx.scene.hline(
        rect.x,
        head.bottom() - 2.0,
        rect.w,
        with_alpha(t.border, 0.35),
    );
    if hdr.editable {
        ctx.hits
            .push(head, HitTarget::Panel(PanelItem::SystemHeader(hdr.index)));
    }
    if hdr.editing {
        // Inline edit controls at the right end of the header (right click opened them).
        let bw = (line * 1.5).round();
        let i = hdr.index;
        let buttons = [
            ("▲", PanelItem::SystemUp(i)),
            ("▼", PanelItem::SystemDown(i)),
            ("+", PanelItem::SystemAdd(i)),
            ("✕", PanelItem::SystemRemove(i)),
            ("⚙", PanelItem::SystemSettings),
        ];
        let mut x = head.right() - buttons.len() as f32 * (bw + 3.0);
        for (glyph, item) in buttons {
            let b = Rect::new(x, head.y + 1.0, bw, head.h - 4.0);
            ctx.scene.fill(b, with_alpha(t.border, 0.22));
            ctx.scene.stroke(b, with_alpha(t.border, 0.7), 1.0);
            ctx.scene
                .text_aligned(b, s, t.text_primary, Align::Center, glyph);
            ctx.hits.push(b, HitTarget::Panel(item));
            x += bw + 3.0;
        }
    }
    let body = Rect::new(rect.x, head.bottom() + 3.0, rect.w, height);
    *rect = rect.below(line + 3.0 + height + 8.0);
    Some(body)
}

/// The height `id` takes (header, body and gap) at width `w`; 0 when it draws nothing.
/// PROCESSES is flexible and counts its header only.
fn widget_height(ctx: &Ctx, state: &ShellState, id: &str, w: f32) -> f32 {
    let line = ctx.line();
    let si = &state.sysinfo;
    let body = match id {
        "host" => line * 3.0 + 4.0,
        "cpu" => {
            let per_row = if w > 260.0 { 4 } else { 2 };
            let rows = si.cpu_cores.len().max(1).div_ceil(per_row);
            line * 2.0 + rows as f32 * (BAR_H + 4.0) + 4.0
        }
        "memory" => {
            let pitch = (w / MEM_COLS as f32).floor().max(3.0);
            line * 2.0 + pitch * MEM_ROWS as f32 + BAR_H + 12.0
        }
        "gpu" => {
            return si
                .gpus
                .iter()
                .map(|g| {
                    let no_data = g.busy_pct.is_none()
                        && g.vram_total_bytes.is_none()
                        && g.clock_mhz.is_none()
                        && g.power_w.is_none()
                        && g.temp_c.is_none();
                    let rows = 1
                        + usize::from(no_data)
                        + usize::from(g.busy_pct.is_some())
                        + usize::from(g.vram_total_bytes.is_some())
                        + usize::from(g.clock_mhz.is_some() || g.power_w.is_some());
                    line + 3.0 + rows as f32 * line + 8.0
                })
                .sum();
        }
        "temperatures" if !si.temps.is_empty() => si.temps.len().min(6).div_ceil(2) as f32 * line,
        "network" => line * 2.0 + 24.0 * 2.0 + 8.0,
        "storage" if !si.disks.is_empty() => {
            si.disks.len().min(MAX_DISKS) as f32 * (line + BAR_H + 2.0)
        }
        // At least a few rows; it grows into whatever room is left (see `plan`).
        "processes" if !si.processes.is_empty() => {
            si.processes.len().min(MIN_PROC_ROWS) as f32 * line
        }
        _ => return 0.0,
    };
    line + 3.0 + body + 8.0
}

/// Drives listed in STORAGE.
const MAX_DISKS: usize = 8;
/// PROCESSES always shows at least this many rows (when it is shown at all).
const MIN_PROC_ROWS: usize = 3;

/// Which widgets are drawn and how many process rows. Widgets are kept in order until one
/// doesn't fit; it and everything after it are left out, so a smaller panel only ever loses
/// sections from the bottom (the bottom section used to flip between PROCESSES and STORAGE
/// as the height changed by a pixel). PROCESSES takes its minimum first and then the room
/// that is left over.
fn plan(ctx: &Ctx, state: &ShellState, h: f32, w: f32) -> (usize, usize) {
    let line = ctx.line();
    let widgets = &state.look.system_widgets;
    let mut used = 0.0;
    let mut shown = 0;
    for id in widgets {
        let wh = widget_height(ctx, state, id, w);
        if used + wh > h {
            break;
        }
        used += wh;
        shown += 1;
    }
    let procs = state.sysinfo.processes.len();
    let proc_rows = if widgets[..shown].iter().any(|w| w == "processes") {
        let extra = ((h - used) / line).floor().max(0.0) as usize;
        (procs.min(MIN_PROC_ROWS) + extra).min(procs)
    } else {
        0
    };
    (shown, proc_rows)
}

/// eDEX-UI's memory grid: 40 × 11 points.
const MEM_COLS: usize = 40;
const MEM_ROWS: usize = 11;

/// Fixed pseudo-random order in which grid points light up (eDEX-UI scatters them).
fn mem_order() -> &'static [usize] {
    static ORDER: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
    ORDER.get_or_init(|| {
        let mut v: Vec<usize> = (0..MEM_COLS * MEM_ROWS).collect();
        let mut seed: u64 = 0x5eed_edec;
        for i in (1..v.len()).rev() {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let j = (seed >> 33) as usize % (i + 1);
            v.swap(i, j);
        }
        v
    })
}

fn fmt_gib(kb: u64) -> String {
    format!("{:.1} GiB", kb as f64 / (1024.0 * 1024.0))
}

/// A network rate given in KiB/s, scaled to a readable unit ("312 KiB/s", "11.8 MiB/s"). The
/// panels used to print the raw KiB/s figure as "kb/s" (kilobits read 8x too low), so a
/// gigabit download showed as "118000 kb/s".
pub fn fmt_rate(kib_per_s: f32) -> String {
    let v = if kib_per_s.is_finite() {
        kib_per_s.max(0.0)
    } else {
        0.0
    };
    if v >= 1024.0 * 1024.0 {
        format!("{:.1} GiB/s", v / (1024.0 * 1024.0))
    } else if v >= 1024.0 {
        format!("{:.1} MiB/s", v / 1024.0)
    } else {
        format!("{v:.0} KiB/s")
    }
}

fn temp_color(t: &crate::theme::Theme, c: f32) -> crate::geometry::Color {
    if c >= 85.0 {
        t.error
    } else if c >= 70.0 {
        t.warning
    } else {
        t.text_primary
    }
}

fn fmt_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d}d {h:02}h {m:02}m")
    } else {
        format!("{h:02}h {m:02}m")
    }
}

/// Draw the System panel (frame and every section in the preset's order).
pub fn draw(ctx: &mut Ctx, rect: Rect, state: &ShellState) {
    let area = ctx.frame(rect, Some("SYSTEM"));
    draw_body(ctx, area, state, false);
}

/// The System sections inside `area`, in `look.system_widgets` order. `editable`: section
/// headers take a right click (move up / down, remove), as in the classic side panel.
pub fn draw_body(ctx: &mut Ctx, area: Rect, state: &ShellState, editable: bool) {
    let mut area = area;
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let si = &state.sysinfo;
    let cw = ctx.metrics.cell_w * 0.9;
    let bar_h = BAR_H;
    let widgets = &state.look.system_widgets;
    let (shown, proc_rows) = plan(ctx, state, area.h, area.w);
    for (wi, id) in widgets.iter().enumerate().take(shown) {
        let hdr = Header {
            index: wi,
            editable,
            editing: editable && state.system_edit == Some(wi),
        };
        match id.as_str() {
            "host" => {
                // Identity
                if let Some(body) = section(ctx, &mut area, hdr, "HOST", line * 3.0 + 4.0) {
                    ctx.label_small(
                        Rect::new(body.x, body.y, body.w, line),
                        &format!("{}  up {}", state.hostname, fmt_uptime(si.uptime_secs)),
                        t.text_primary,
                    );
                    ctx.label_small(
                        Rect::new(body.x, body.y + line, body.w, line),
                        &si.kernel,
                        t.text_secondary,
                    );
                    ctx.label_small(
                        Rect::new(body.x, body.y + line * 2.0, body.w, line),
                        &format!(
                            "load {:.2} {:.2} {:.2}",
                            si.load_avg[0], si.load_avg[1], si.load_avg[2]
                        ),
                        t.text_secondary,
                    );
                }
            }
            "cpu" => {
                // CPU
                let cores = si.cpu_cores.len().max(1);
                let per_row = if area.w > 260.0 { 4 } else { 2 };
                let core_rows = cores.div_ceil(per_row);
                let cpu_h = line * 2.0 + core_rows as f32 * (bar_h + 4.0) + 4.0;
                if let Some(body) = section(ctx, &mut area, hdr, "CPU", cpu_h) {
                    let avg = if si.cpu_cores.is_empty() {
                        0.0
                    } else {
                        si.cpu_cores.iter().sum::<f32>() / cores as f32
                    };
                    let model: String = si.cpu_model.chars().take((body.w / cw) as usize).collect();
                    ctx.label_small(
                        Rect::new(body.x, body.y, body.w, line),
                        &model,
                        t.text_secondary,
                    );
                    let mut info = format!("{avg:.0}%  {} MHz", si.cpu_freq_mhz);
                    if let Some(temp) = si.cpu_temp_c {
                        info.push_str(&format!("  {temp:.0}°C"));
                    }
                    ctx.label_small(
                        Rect::new(body.x, body.y + line, body.w, line),
                        &info,
                        t.text_primary,
                    );
                    let gap = 6.0;
                    let bw = ((body.w - gap * (per_row as f32 - 1.0)) / per_row as f32).floor();
                    for (i, pct) in si.cpu_cores.iter().enumerate() {
                        let r = i / per_row;
                        let c = i % per_row;
                        let br = Rect::new(
                            body.x + c as f32 * (bw + gap),
                            body.y + line * 2.0 + r as f32 * (bar_h + 4.0),
                            bw,
                            bar_h,
                        );
                        ctx.meter(br, pct / 100.0, t.border);
                    }
                }
            }
            "memory" => {
                // Memory: the eDEX-UI point grid. Used memory lights points brightly, reclaimable cache
                // dimly; the lit points are scattered, as in eDEX-UI.
                let cols = MEM_COLS;
                let pitch = (area.w / cols as f32).floor().max(3.0);
                let grid_h = pitch * MEM_ROWS as f32;
                if let Some(body) = section(
                    ctx,
                    &mut area,
                    hdr,
                    "MEMORY",
                    line * 2.0 + grid_h + bar_h + 12.0,
                ) {
                    ctx.scene.text_aligned(
                        Rect::new(body.x, body.y, body.w, line),
                        small,
                        t.text_primary,
                        Align::Left,
                        format!(
                            "USING {} OUT OF {}",
                            fmt_gib(si.ram_used_kb),
                            fmt_gib(si.ram_total_kb)
                        ),
                    );
                    let total = si.ram_total_kb.max(1) as f32;
                    let points = MEM_COLS * MEM_ROWS;
                    let used = ((si.ram_used_kb as f32 / total) * points as f32).round() as usize;
                    let cached =
                        ((si.ram_cached_kb as f32 / total) * points as f32).round() as usize;
                    let dot = (pitch * 0.62).round().max(2.0);
                    let gx = body.x + (body.w - pitch * cols as f32) / 2.0;
                    let gy = body.y + line + 2.0;
                    for (rank, &cell) in mem_order().iter().enumerate() {
                        let color = if rank < used {
                            t.border
                        } else if rank < used + cached {
                            with_alpha(t.border, 0.38)
                        } else {
                            with_alpha(t.border, 0.1)
                        };
                        let (r, c) = (cell / cols, cell % cols);
                        ctx.scene.fill(
                            Rect::new(
                                gx + c as f32 * pitch + (pitch - dot) / 2.0,
                                gy + r as f32 * pitch + (pitch - dot) / 2.0,
                                dot,
                                dot,
                            ),
                            color,
                        );
                    }
                    let swap = if si.swap_total_kb > 0 {
                        si.swap_used_kb as f32 / si.swap_total_kb as f32
                    } else {
                        0.0
                    };
                    let sy = gy + grid_h + 4.0;
                    ctx.label_small(Rect::new(body.x, sy, 44.0, line), "SWAP", t.text_secondary);
                    ctx.meter(
                        Rect::new(
                            body.x + 46.0,
                            sy + (line - bar_h) / 2.0,
                            body.w - 46.0 - 70.0,
                            bar_h,
                        ),
                        swap,
                        t.accent,
                    );
                    ctx.scene.text_aligned(
                        Rect::new(body.right() - 68.0, sy, 68.0, line),
                        small,
                        t.text_secondary,
                        Align::Right,
                        fmt_gib(si.swap_used_kb),
                    );
                }
            }
            "gpu" => {
                // GPUs: one block per card.
                for (i, g) in si.gpus.iter().enumerate() {
                    let no_data = g.busy_pct.is_none()
                        && g.vram_total_bytes.is_none()
                        && g.clock_mhz.is_none()
                        && g.power_w.is_none()
                        && g.temp_c.is_none();
                    let rows = 1
                        + usize::from(no_data)
                        + usize::from(g.busy_pct.is_some())
                        + usize::from(g.vram_total_bytes.is_some())
                        + usize::from(g.clock_mhz.is_some() || g.power_w.is_some());
                    let mut title = if si.gpus.len() > 1 {
                        format!("GPU {i}")
                    } else {
                        "GPU".to_string()
                    };
                    if g.shell && si.gpus.len() > 1 {
                        title.push_str(" · SHELL");
                    }
                    let Some(body) = section(ctx, &mut area, hdr, &title, rows as f32 * line)
                    else {
                        break;
                    };
                    let mut y = body.y;
                    let temp_w = 52.0;
                    let name: String = g
                        .name
                        .chars()
                        .take(((body.w - temp_w) / cw).max(6.0) as usize)
                        .collect();
                    ctx.label_small(
                        Rect::new(body.x, y, body.w - temp_w, line),
                        &name,
                        t.text_primary,
                    );
                    if let Some(temp) = g.temp_c {
                        ctx.scene.text_aligned(
                            Rect::new(body.right() - temp_w, y, temp_w, line),
                            small,
                            temp_color(t, temp),
                            Align::Right,
                            format!("{temp:.0}°C"),
                        );
                    }
                    y += line;
                    let meter_row = |ctx: &mut Ctx,
                                     y: f32,
                                     label: &str,
                                     frac: f32,
                                     value: String| {
                        ctx.label_small(Rect::new(body.x, y, 44.0, line), label, t.text_secondary);
                        // The value's measured width decides where the meter ends (a fixed
                        // 88 px cut "1.3 GiB/11.9 GiB" under the meter).
                        let vw = (ctx.text_w(&value, small) + 6.0).min(body.w * 0.5);
                        ctx.meter(
                            Rect::new(
                                body.x + 46.0,
                                y + (line - bar_h) / 2.0,
                                (body.w - 46.0 - vw - 6.0).max(10.0),
                                bar_h,
                            ),
                            frac,
                            t.border,
                        );
                        ctx.scene.text_aligned(
                            Rect::new(body.right() - vw, y, vw, line),
                            small,
                            t.text_secondary,
                            Align::Right,
                            value,
                        );
                    };
                    if let Some(busy) = g.busy_pct {
                        meter_row(ctx, y, "LOAD", busy / 100.0, format!("{busy:.0}%"));
                        y += line;
                    }
                    if let (Some(used), Some(total)) = (g.vram_used_bytes, g.vram_total_bytes) {
                        let frac = used as f32 / total.max(1) as f32;
                        meter_row(
                            ctx,
                            y,
                            // Integrated GPUs: dedicated carve-out plus shared system memory.
                            if g.shared_memory { "MEM" } else { "VRAM" },
                            frac,
                            format!("{}/{}", fmt_gib(used / 1024), fmt_gib(total / 1024)),
                        );
                        y += line;
                    }
                    if no_data {
                        ctx.label_small(
                            Rect::new(body.x, y, body.w, line),
                            "no sensors exposed by the driver",
                            t.text_dim,
                        );
                    }
                    if g.clock_mhz.is_some() || g.power_w.is_some() {
                        let mut info = String::new();
                        if let Some(c) = g.clock_mhz {
                            info.push_str(&format!("{c} MHz"));
                        }
                        if let Some(p) = g.power_w {
                            if !info.is_empty() {
                                info.push_str("  ");
                            }
                            info.push_str(&format!("{p:.0} W"));
                        }
                        ctx.label_small(
                            Rect::new(body.x, y, body.w, line),
                            &info,
                            t.text_secondary,
                        );
                    }
                }
            }
            "temperatures" => {
                // Temperatures: two columns, hottest first.
                let shown = si.temps.len().min(6);
                if shown > 0 {
                    let rows = shown.div_ceil(2);
                    if let Some(body) =
                        section(ctx, &mut area, hdr, "TEMPERATURES", rows as f32 * line)
                    {
                        let col_w = (body.w - 12.0) / 2.0;
                        for (i, (label, temp)) in si.temps.iter().take(shown).enumerate() {
                            let x = body.x + (i % 2) as f32 * (col_w + 12.0);
                            let y = body.y + (i / 2) as f32 * line;
                            let name: String = label
                                .chars()
                                .take(((col_w - 44.0) / cw).max(3.0) as usize)
                                .collect();
                            ctx.label_small(
                                Rect::new(x, y, col_w - 44.0, line),
                                &name,
                                t.text_secondary,
                            );
                            ctx.scene.text_aligned(
                                Rect::new(x + col_w - 44.0, y, 44.0, line),
                                small,
                                temp_color(t, *temp),
                                Align::Right,
                                format!("{temp:.0}°"),
                            );
                        }
                    }
                }
            }
            "network" => {
                // Network
                let graph_h = 24.0;
                if let Some(body) = section(
                    ctx,
                    &mut area,
                    hdr,
                    "NETWORK",
                    line * 2.0 + graph_h * 2.0 + 8.0,
                ) {
                    let iface = if si.net_iface.is_empty() {
                        "no link".to_string()
                    } else {
                        format!("{}  {}", si.net_iface, si.net_ip)
                    };
                    ctx.label_small(
                        Rect::new(body.x, body.y, body.w, line),
                        &iface,
                        t.text_secondary,
                    );
                    let peak = si
                        .net_tx_history
                        .iter()
                        .chain(si.net_rx_history.iter())
                        .cloned()
                        .fold(1.0f32, f32::max);
                    const SLOTS: usize = 60;
                    let norm = |v: &[f32]| {
                        let mut out = vec![0.0f32; SLOTS.saturating_sub(v.len())];
                        out.extend(v.iter().rev().take(SLOTS).rev().map(|x| x / peak));
                        out
                    };
                    let tx = Rect::new(body.x, body.y + line, body.w, graph_h);
                    ctx.scene.sparkline(
                        tx,
                        &norm(&si.net_tx_history),
                        with_alpha(t.accent, 0.8),
                        with_alpha(t.border, 0.08),
                    );
                    ctx.scene.text_aligned(
                        Rect::new(tx.x + 4.0, tx.y, tx.w - 8.0, line),
                        small,
                        t.text_dim,
                        Align::Right,
                        format!("▲ {}", fmt_rate(si.net_tx_kbps)),
                    );
                    let rx = Rect::new(body.x, tx.bottom() + 4.0, body.w, graph_h);
                    ctx.scene.sparkline(
                        rx,
                        &norm(&si.net_rx_history),
                        with_alpha(t.border, 0.8),
                        with_alpha(t.border, 0.08),
                    );
                    ctx.scene.text_aligned(
                        Rect::new(rx.x + 4.0, rx.y, rx.w - 8.0, line),
                        small,
                        t.text_dim,
                        Align::Right,
                        format!("▼ {}", fmt_rate(si.net_rx_kbps)),
                    );
                }
            }
            "storage" => {
                // One row per physical drive (all of them, mounted or not).
                let disks = si.disks.len().min(MAX_DISKS);
                if disks > 0 {
                    if let Some(body) = section(
                        ctx,
                        &mut area,
                        hdr,
                        "STORAGE",
                        disks as f32 * (line + bar_h + 2.0),
                    ) {
                        for (i, d) in si.disks.iter().take(disks).enumerate() {
                            let y = body.y + i as f32 * (line + bar_h + 2.0);
                            let (left, right, color) = if d.mounted {
                                (
                                    d.mount.clone(),
                                    format!("{} / {}", d.used_str, d.total_str),
                                    t.text_primary,
                                )
                            } else {
                                (
                                    format!("{} (not mounted)", d.drive),
                                    d.total_str.clone(),
                                    t.text_dim,
                                )
                            };
                            let rw = (ctx.text_w(&right, small) + 6.0).min(body.w * 0.5);
                            let left = ctx.fit_text(&left, body.w - rw - 6.0, small);
                            ctx.label_small(Rect::new(body.x, y, body.w - rw, line), &left, color);
                            ctx.scene.text_aligned(
                                Rect::new(body.right() - rw, y, rw, line),
                                small,
                                t.text_secondary,
                                Align::Right,
                                right,
                            );
                            ctx.meter(
                                Rect::new(body.x, y + line, body.w, bar_h),
                                if d.mounted { d.used_pct } else { 0.0 },
                                if d.mounted { t.border } else { t.text_dim },
                            );
                        }
                    }
                }
            }
            // Processes: its share of the room comes from `plan`.
            "processes" if proc_rows > 0 => {
                if let Some(body) =
                    section(ctx, &mut area, hdr, "PROCESSES", proc_rows as f32 * line)
                {
                    for (i, p) in si.processes.iter().take(proc_rows).enumerate() {
                        let y = body.y + i as f32 * line;
                        // Measured to the name column (the old character count ran 56 px
                        // into the CPU% column, so long names overprinted it).
                        let name = ctx.fit_text(&p.name, (body.w - 170.0).max(0.0), small);
                        ctx.label_small(
                            Rect::new(body.x, y, 56.0, line),
                            &p.pid.to_string(),
                            t.text_dim,
                        );
                        ctx.label_small(
                            Rect::new(body.x + 56.0, y, body.w - 166.0, line),
                            &name,
                            t.text_primary,
                        );
                        ctx.scene.text_aligned(
                            Rect::new(body.right() - 110.0, y, 50.0, line),
                            small,
                            t.text_secondary,
                            Align::Right,
                            format!("{:.0}%", p.cpu_pct),
                        );
                        ctx.scene.text_aligned(
                            Rect::new(body.right() - 56.0, y, 56.0, line),
                            small,
                            t.text_secondary,
                            Align::Right,
                            p.mem_str.clone(),
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header_y(scene: &crate::scene::Scene, title: &str) -> Option<f32> {
        scene
            .texts
            .iter()
            .find(|t| t.spans.iter().any(|s| s.text == title))
            .map(|t| t.bounds.y)
    }

    fn render(state: &ShellState, editable: bool) -> (crate::scene::Scene, crate::hit::HitMap) {
        let mut scene = crate::scene::Scene::new(400.0, 1000.0, [0.0; 4]);
        let mut hits = crate::hit::HitMap::default();
        {
            let mut ctx = Ctx {
                scene: &mut scene,
                hits: &mut hits,
                theme: &state.theme,
                metrics: &state.metrics,
                pulse: 0.5,
            };
            draw_body(
                &mut ctx,
                Rect::new(0.0, 0.0, 400.0, 1000.0),
                state,
                editable,
            );
        }
        (scene, hits)
    }

    #[test]
    fn sections_follow_the_configured_order() {
        let mut state = ShellState::new(
            crate::theme::builtin_edex(),
            crate::layout::Metrics::default(),
        );
        state.sysinfo.processes = (0..40)
            .map(|i| crate::state::ProcDisplay {
                pid: i,
                name: format!("p{i}"),
                cpu_pct: 1.0,
                mem_str: "1M".into(),
            })
            .collect();
        state.look.system_widgets = vec!["processes".into(), "cpu".into(), "host".into()];
        let (scene, hits) = render(&state, false);
        let (p, c, h) = (
            header_y(&scene, "PROCESSES").unwrap(),
            header_y(&scene, "CPU").unwrap(),
            header_y(&scene, "HOST").unwrap(),
        );
        assert!(p < c && c < h, "{p} {c} {h}");
        assert!(
            header_y(&scene, "MEMORY").is_none(),
            "hidden sections are not drawn"
        );
        // PROCESSES first leaves room for the sections after it.
        assert!(h + 20.0 < 1000.0);
        assert!(hits
            .rect_of(HitTarget::Panel(PanelItem::SystemHeader(0)))
            .is_none());
        // Editable (classic panel): headers take clicks; the edited one shows its buttons.
        state.system_edit = Some(1);
        let (_, hits) = render(&state, true);
        assert!(hits
            .rect_of(HitTarget::Panel(PanelItem::SystemHeader(2)))
            .is_some());
        assert!(hits
            .rect_of(HitTarget::Panel(PanelItem::SystemUp(1)))
            .is_some());
        assert!(hits
            .rect_of(HitTarget::Panel(PanelItem::SystemUp(0)))
            .is_none());
    }

    #[test]
    fn network_rates_scale_their_unit() {
        assert_eq!(fmt_rate(312.4), "312 KiB/s");
        assert_eq!(fmt_rate(120_000.0), "117.2 MiB/s");
        assert_eq!(fmt_rate(2.0 * 1024.0 * 1024.0), "2.0 GiB/s");
        assert_eq!(fmt_rate(f32::NAN), "0 KiB/s");
        assert_eq!(fmt_rate(-5.0), "0 KiB/s");
    }

    #[test]
    fn long_process_names_stay_out_of_the_cpu_column() {
        let mut state = ShellState::new(
            crate::theme::builtin_edex(),
            crate::layout::Metrics::default(),
        );
        state.sysinfo.processes = vec![crate::state::ProcDisplay {
            pid: 1,
            name: "a-very-long-process-name-that-never-ends-at-all-really".into(),
            cpu_pct: 42.0,
            mem_str: "1M".into(),
        }];
        state.look.system_widgets = vec!["processes".into()];
        let (scene, _) = render(&state, false);
        let name = scene
            .texts
            .iter()
            .find(|t| t.spans.iter().any(|s| s.text.starts_with("a-very")))
            .unwrap();
        let cpu = scene
            .texts
            .iter()
            .find(|t| t.spans.iter().any(|s| s.text == "42%"))
            .unwrap();
        let text: String = name.spans.iter().map(|s| s.text.as_str()).collect();
        assert!(text.ends_with('…'), "{text}");
        let size = (state.metrics.ui_font * 0.85).round();
        let drawn = crate::widgets::text_w(&state.metrics, &text, size);
        // The CPU% column is 50 px wide and right-aligned; "42%" takes its right part.
        assert!(name.bounds.x + drawn <= cpu.bounds.x + 2.0, "{drawn}");
    }

    #[test]
    fn memory_grid_order_is_a_permutation() {
        let mut o = mem_order().to_vec();
        assert_ne!(o[..10], (0..10).collect::<Vec<_>>()[..]);
        o.sort();
        assert_eq!(o, (0..MEM_COLS * MEM_ROWS).collect::<Vec<_>>());
    }
}
