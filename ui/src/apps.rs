//! System monitor, training view and system info.

use crate::theme::{paint, theme};
use crate::canvas::{mix, Font, Rect};
use crate::desktop::{Action, Snapshot, Ui, VERSION};
use crate::files::file_size;
use crate::{Score, Scores, Training, GRID, SAMPLES};
use alloc::format;
use alloc::string::String;

fn bytes(n: usize) -> String {
    if n >= 1 << 20 {
        format!("{}M", n >> 20)
    } else {
        format!("{}K", n >> 10)
    }
}

/// A label on the left and its value on the right.
fn heading(ui: &mut Ui, r: Rect, label: &str, value: &str) {
    ui.canvas.text(r.x, r.y, label, theme().dim, Font::Regular);
    ui.canvas.text(r.right() - Font::Bold.width(value), r.y, value, theme().text, Font::Bold);
}

fn bar(ui: &mut Ui, r: Rect, used: usize, size: usize, color: u32) {
    ui.canvas.round(r, r.h / 2, theme().well);
    if used > 0 && size > 0 {
        let w = (r.w as u64 * used.min(size) as u64 / size as u64) as i32;
        ui.canvas.round(Rect::new(r.x, r.y, w.max(r.h), r.h), r.h / 2, color);
    }
}

pub fn monitor(ui: &mut Ui, area: Rect, s: &Snapshot) {
    let r = area.inset(16);
    let mut y = r.y;

    heading(ui, Rect::new(r.x, y, r.w, 18), "Processor", &format!("{}%", s.cpu.last().unwrap_or(&0)));
    let graph = Rect::new(r.x, y + 24, r.w, 84);
    ui.canvas.round(graph, 6, theme().well);
    ui.canvas.chart(graph.inset(4), &s.cpu, 100, theme().accent);
    y = graph.bottom() + 16;

    for (label, used, size) in [
        ("AI job memory", s.stats.pool_used, s.stats.pool_size),
        ("Kernel memory", s.stats.kernel_used, s.stats.kernel_size),
    ] {
        heading(ui, Rect::new(r.x, y, r.w, 18), label, &format!("{} of {}", bytes(used), bytes(size)));
        bar(ui, Rect::new(r.x, y + 24, r.w, 8), used, size, theme().teal);
        y += 48;
    }

    let gap = 8;
    let w = (r.w - 2 * gap) / 3;
    for (i, (label, command)) in
        [("Train", "run train --mem 8M"), ("Benchmark", "run bench"), ("Busy loop", "run spin --prio low")]
            .into_iter()
            .enumerate()
    {
        let b = Rect::new(r.x + i as i32 * (w + gap), y, w, 32);
        ui.button(b, label, Action::Run(command), i == 0);
    }
    y += 48;

    // Columns by character position: id, job, state, memory, cpu.
    let a = Font::Mono.advance();
    let at = |col: i32| r.x + col * a;
    for (col, title) in [(0, "ID"), (5, "Job"), (13, "State"), (22, "Peak/Budget"), (38, "CPU")] {
        ui.canvas.text(at(col), y, title, theme().dim, Font::Regular);
    }
    y += 22;
    ui.canvas.fill(Rect::new(r.x, y, r.w, 1), theme().line);
    y += 6;
    if s.jobs.is_empty() {
        ui.canvas.text(r.x, y + 4, "No jobs yet. Start one above.", theme().dim, Font::Regular);
    }
    // Newest first, active ones on top.
    for active in [true, false] {
        for j in s.jobs.iter().rev().filter(|j| j.active == active) {
            if y + 26 > r.bottom() {
                return;
            }
            let text = if active { theme().text } else { theme().dim };
            let state = match j.state {
                "running" => theme().accent,
                "done" => theme().teal,
                "failed" => theme().red,
                _ => theme().dim,
            };
            let ty = y + 5;
            ui.canvas.text(at(0), ty, &format!("{}", j.id), text, Font::Regular);
            ui.canvas.text(at(5), ty, j.name, text, Font::Regular);
            ui.canvas.text(at(13), ty, j.state, state, Font::Regular);
            ui.canvas.text(at(22), ty, &format!("{}/{}", bytes(j.peak), bytes(j.budget)), text, Font::Regular);
            let cpu = format!("{}.{}s", j.cpu_ms / 1000, j.cpu_ms % 1000 / 100);
            ui.canvas.text(at(38), ty, &cpu, text, Font::Regular);
            if active {
                ui.button(Rect::new(r.right() - 56, y + 1, 56, 24), "Stop", Action::Kill(j.id), false);
            }
            y += 28;
            if !j.said.is_empty() && y + 20 <= r.bottom() {
                let color = if j.state == "failed" { theme().red } else { theme().dim };
                ui.canvas.text(at(5), y - 3, &Font::Small.fit(&j.said, r.right() - at(5)), color, Font::Small);
                y += 18;
            }
        }
    }
}

pub fn lab(ui: &mut Ui, area: Rect, t: &Training) {
    let r = area.inset(16);
    let side = r.h.min(r.w * 55 / 100);
    let map = Rect::new(r.x, r.y, side, side);
    let panel = Rect::new(map.right() + 20, r.y, r.right() - map.right() - 20, r.h);

    if t.job == 0 {
        ui.canvas.round(map, 6, theme().well);
        let hint = "No training yet";
        let x = map.x + (map.w - Font::Regular.width(hint)) / 2;
        ui.canvas.text(x, map.y + map.h / 2 - 8, hint, theme().dim, Font::Regular);
    } else {
        decision_map(ui, map, t);
    }

    let mut y = panel.y;
    let accuracy = if t.job == 0 { String::from("--") } else { format!("{}%", t.correct as usize * 100 / SAMPLES) };
    ui.canvas.text(panel.x, y, &accuracy, theme().text, Font::Large);
    ui.canvas.text(panel.x, y + 28, "points classified correctly", theme().dim, Font::Regular);
    y += 58;

    let loss = &t.loss[..t.loss_len];
    let now = loss.last().copied().unwrap_or(0);
    heading(ui, Rect::new(panel.x, y, panel.w, 18), "Loss", &format!("{}.{:03}", now / 1000, now % 1000));
    // A loaded network is tested once, without training steps.
    let step = if t.job != 0 && t.steps == 0 { String::from("loaded") } else { format!("{}/{}", t.step, t.steps) };
    heading(ui, Rect::new(panel.x, y + 20, panel.w, 18), "Step", &step);
    let graph = Rect::new(panel.x, y + 44, panel.w, (panel.bottom() - 44 - (y + 44)).max(0));
    ui.canvas.round(graph, 6, theme().well);
    ui.canvas.chart(graph.inset(4), loss, loss.iter().copied().max().unwrap_or(0), theme().accent);

    let half = (panel.w - 8) / 2;
    let b = Rect::new(panel.x, panel.bottom() - 32, half, 32);
    ui.button(b, "Train network", Action::Run("run train --mem 8M"), true);
    let b = Rect::new(panel.x + half + 8, b.y, half, 32);
    ui.button(b, "Test saved", Action::Run("run infer --mem 8M"), false);
}

/// What the network answers for every point of the input square, with the
/// training points on top.
fn decision_map(ui: &mut Ui, map: Rect, t: &Training) {
    let clip = map.intersect(ui.canvas.clip);
    let scale = (GRID as i32 - 1) * 256;
    for y in clip.y..clip.bottom() {
        let gy = (y - map.y) * scale / map.h;
        let (iy, fy) = ((gy >> 8) as usize, (gy & 255) as u32);
        for x in clip.x..clip.right() {
            let gx = (x - map.x) * scale / map.w;
            let (ix, fx) = ((gx >> 8) as usize, (gx & 255) as u32);
            let g = |dx: usize, dy: usize| t.grid[(iy + dy).min(GRID - 1) * GRID + (ix + dx).min(GRID - 1)] as u32;
            let top = g(0, 0) * (256 - fx) + g(1, 0) * fx;
            let bottom = g(0, 1) * (256 - fx) + g(1, 1) * fx;
            let p = (top * (256 - fy) + bottom * fy) >> 16;
            ui.canvas.set(x, y, mix(paint::MAP.0, paint::MAP.1, p), 256);
        }
    }
    for &[px, py, label] in &t.points {
        let x = map.x + px as i32 * (map.w - 1) / 255;
        let y = map.y + py as i32 * (map.h - 1) / 255;
        let color = if label == 1 { theme().accent } else { theme().teal };
        ui.canvas.clipped(map, |c| {
            c.round(Rect::new(x - 3, y - 3, 7, 7), 3, theme().well);
            c.round(Rect::new(x - 2, y - 2, 5, 5), 2, color);
        });
    }
}

/// Results of `run bench`, the same tests that `cargo run -p bench --example suite`
/// runs on Linux, as glowing meters on a scale of powers of ten.
pub fn bench(ui: &mut Ui, area: Rect, b: &Scores, s: &Snapshot) {
    let r = area.inset(18);
    let running = s.jobs.iter().any(|j| j.id == b.job && j.active);
    ui.canvas.text(r.x, r.y, "AI + security benchmark", theme().text, Font::Large);
    let note = match (b.job, running) {
        (0, _) => String::from("Six tests, the same code as on Linux. Every core takes part."),
        (job, true) => format!("Job {job} is measuring{}", &"..."[..(s.stats.uptime_ms / 400 % 4) as usize]),
        (job, false) => format!("Job {job}: {} tests done", b.len),
    };
    ui.canvas.text(r.x, r.y + 30, &note, theme().dim, Font::Regular);

    let mut y = r.y + 66;
    for (security, title, color) in [(false, "AI", theme().accent), (true, "SECURITY", theme().cyan)] {
        ui.canvas.text(r.x, y, title, color, Font::Bold);
        ui.canvas.fill(Rect::new(r.x + Font::Bold.width(title) + 10, y + 9, r.w - Font::Bold.width(title) - 10, 1), theme().line);
        y += 26;
        for score in b.rows[..b.len].iter().filter(|x| x.security == security) {
            let value = format!("{}.{:02} {}", score.milli / 1000, score.milli % 1000 / 10, score.unit);
            heading(ui, Rect::new(r.x, y, r.w, 18), score.name, &value);
            meter(ui, Rect::new(r.x, y + 24, r.w, 8), score, color);
            y += 46;
        }
        y += 6;
    }

    let by = r.bottom() - 32;
    let label = if running { "Running..." } else { "Run benchmark" };
    ui.button(Rect::new(r.x, by, 170, 32), label, Action::Run("run bench --mem 256M"), !running);
    let hint = "On Linux: cargo run -p bench --example suite";
    ui.canvas.text(r.right() - Font::Small.width(hint), by + 9, hint, theme().dim, Font::Small);
}

/// A bar on a scale of powers of ten: three of them from a modest machine's
/// value for the unit, so very different speeds still fit and compare.
fn meter(ui: &mut Ui, r: Rect, score: &Score, color: u32) {
    let low = match score.unit {
        "GB/s" => 100,      // 0.1 GB/s
        "MB/s" => 10_000,   // 10 MB/s
        _ => 1_000,         // 1 GFLOPS
    };
    let decades = libm::log10f(score.milli.max(1) as f32 / low as f32).clamp(0.0, 3.0);
    let w = ((r.w as f32 * decades / 3.0) as i32).max(r.h);
    ui.canvas.round(r, r.h / 2, theme().well);
    // A soft glow under the bar, then the bar, then a bright tip.
    ui.canvas.tint(Rect::new(r.x, r.y - 3, w, r.h + 6), color, 40);
    ui.canvas.round(Rect::new(r.x, r.y, w, r.h), r.h / 2, color);
    ui.canvas.round(Rect::new(r.x + w - r.h, r.y, r.h, r.h), r.h / 2, mix(color, theme().ink, 150));
    for decade in 1..3 {
        ui.canvas.fill(Rect::new(r.x + r.w * decade / 3, r.y + r.h + 3, 1, 4), theme().line);
    }
}

pub fn about(ui: &mut Ui, area: Rect, s: &Snapshot, cpu_name: &str, disk: Option<(u64, u64)>) {
    let disk = match disk {
        Some((used, total)) => format!("{} used of {}", file_size(used), file_size(total)),
        None => String::from("none"),
    };
    let r = area.inset(20);
    ui.canvas.text(r.x, r.y, VERSION, theme().text, Font::Large);
    ui.canvas.text(r.x, r.y + 32, "An operating system for AI work, written in Rust.", theme().dim, Font::Regular);
    let up = s.stats.uptime_ms / 1000;
    let rows = [
        ("Processor", String::from(cpu_name)),
        ("Memory for AI", bytes(s.stats.pool_size)),
        ("Disk", disk),
        ("Screen", format!("{} x {}", ui.canvas.w, ui.canvas.h)),
        ("Running for", format!("{}:{:02}:{:02}", up / 3600, up / 60 % 60, up % 60)),
    ];
    let mut y = r.y + 72;
    for (label, value) in rows {
        ui.canvas.text(r.x, y, label, theme().dim, Font::Regular);
        ui.canvas.text(r.x + 140, y, &value, theme().text, Font::Regular);
        y += 26;
    }
    let by = r.bottom() - 32;
    ui.button(Rect::new(r.x, by, 110, 32), "Restart", Action::Run("reboot"), false);
    ui.button(Rect::new(r.x + 118, by, 110, 32), "Shut down", Action::Run("shutdown"), false);
    ui.button(Rect::new(r.x + 236, by, 150, 32), &format!("Theme: {}", theme().name), Action::Theme, false);
}
