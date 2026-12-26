//! What sits on the desktop itself: a large clock with a greeting, and a card
//! for each job that ends, which goes away by itself after a few seconds.

use crate::theme::{paint, theme, DARK};
use crate::arabic::{self, tr};
use crate::canvas::{Color, Font, Rect};
use crate::clock::date;
use crate::desktop::{Action, Ui};
use crate::wallpaper::Backdrop;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use sh::time::{DAYS, MONTHS};

/// How long a card stays.
const SHOWN_MS: u64 = 6000;
/// Cards on screen at once; older ones go first.
const MOST: usize = 3;
pub const CARD_W: i32 = 330;
const CARD_H: i32 = 62;

pub struct Toast {
    pub title: String,
    pub body: String,
    end: End,
    until_ms: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    Done,
    Failed,
    Stopped,
}

impl End {
    fn color(self) -> Color {
        match self {
            End::Done => theme().teal,
            End::Failed => theme().red,
            End::Stopped => theme().accent,
        }
    }
}

#[derive(Default)]
pub struct Toasts {
    pub list: Vec<Toast>,
}

impl Toasts {
    /// A card for a system message that says a job ended, as
    /// "[job 3] done hello.exe exited with 0". Whether one was added.
    pub fn take(&mut self, message: &str, now_ms: u64) -> bool {
        let Some(rest) = message.strip_prefix("[job ") else { return false };
        let Some((id, rest)) = rest.split_once("] ") else { return false };
        let (state, body) = rest.split_once(' ').unwrap_or((rest, ""));
        let (what, end) = match state {
            "done" => ("finished", End::Done),
            "failed" => ("failed", End::Failed),
            "stopped" => ("was stopped", End::Stopped),
            _ => return false,
        };
        if id.parse::<u32>().is_err() {
            return false;
        }
        let title = format!("{} {id} {}", tr("Job"), tr(what));
        if self.list.len() == MOST {
            self.list.remove(0);
        }
        self.list.push(Toast { title, body: body.into(), end, until_ms: now_ms + SHOWN_MS });
        true
    }

    /// Drop cards whose time is up. Whether any went.
    pub fn expire(&mut self, now_ms: u64) -> bool {
        let before = self.list.len();
        self.list.retain(|t| t.until_ms > now_ms);
        self.list.len() != before
    }

    pub fn dismiss(&mut self, i: usize) {
        if i < self.list.len() {
            self.list.remove(i);
        }
    }
}

/// Where cards can be, with their shadows.
pub fn toast_area(w: i32, top: i32) -> Rect {
    Rect::new(w - CARD_W - 16, top + 10, CARD_W, MOST as i32 * (CARD_H + 10)).inset(-20)
}

pub fn draw_toasts(ui: &mut Ui, toasts: &Toasts, top: i32, glass: &Backdrop) {
    let w = ui.canvas.w;
    for (k, (i, t)) in toasts.list.iter().enumerate().rev().enumerate() {
        let r = Rect::new(w - CARD_W - 16, top + 10 + k as i32 * (CARD_H + 10), CARD_W, CARD_H);
        let hover = ui.hovers(Action::Dismiss(i));
        ui.canvas.shadow(r, 18, 120);
        ui.canvas.glass(r, 16, glass, theme().panel, if hover { 200 } else { 215 });
        ui.canvas.outline(r, 16, t.end.color(), if hover { 200 } else { 110 });
        // A light in the job's color, with a mark for how it ended.
        let (cx, cy) = (r.x + 30, r.y + CARD_H / 2);
        ui.canvas.disc(cx * 16, cy * 16, 15 * 16, t.end.color());
        let (x, y) = (cx * 16, cy * 16);
        let ink = theme().well;
        if t.end == End::Done {
            ui.canvas.line((x - 80, y), (x - 24, y + 56), 30, ink);
            ui.canvas.line((x - 24, y + 56), (x + 80, y - 56), 30, ink);
        } else if t.end == End::Failed {
            ui.canvas.line((x - 60, y - 60), (x + 60, y + 60), 30, ink);
            ui.canvas.line((x - 60, y + 60), (x + 60, y - 60), 30, ink);
        } else {
            ui.canvas.fill(Rect::new(cx - 5, cy - 6, 3, 12), ink);
            ui.canvas.fill(Rect::new(cx + 2, cy - 6, 3, 12), ink);
        }
        let room = CARD_W - 70;
        ui.canvas.text(r.x + 56, r.y + 12, &Font::Bold.fit(&t.title, room), theme().text, Font::Bold);
        ui.canvas.text(r.x + 56, r.y + 34, &Font::Small.fit(&t.body, room), theme().dim, Font::Small);
        ui.hit(r, Action::Dismiss(i));
    }
}

/// The date and the time of day, as the top bar and the clock show them.
pub fn day_and_time(time: u64) -> (String, String) {
    let t = date(time);
    let time = format!("{:02}:{:02}", t.hour, t.minute);
    if arabic::on() {
        let month = arabic::MONTHS[(t.month as usize + 11) % 12];
        let day = format!("{} {} {}", arabic::DAYS[t.weekday % 7], t.day, month);
        return (arabic::digits(&day), arabic::digits(&time));
    }
    (format!("{}, {} {}", DAYS[t.weekday % 7], t.day, MONTHS[(t.month as usize + 11) % 12]), time)
}

fn greeting(time: u64) -> &'static str {
    match date(time).hour {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

/// Where the desktop clock goes, on screens with room for it.
pub fn clock_area(w: i32, h: i32, top: i32) -> Option<Rect> {
    (w >= 900 && h >= 600).then(|| Rect::new(56, top + 40, 420, 150))
}

/// The time in large letters, the date, and a greeting, on the wallpaper.
pub fn draw_clock(ui: &mut Ui, r: Rect, time: u64) {
    let (day, clock) = day_and_time(time);
    let c = &mut ui.canvas;
    // Each line twice, a dark copy a little lower first, so it reads on any wallpaper.
    let lines = [
        (r.y, tr(greeting(time)), DARK.cyan, Font::Bold),
        (r.y + 24, clock.as_str(), paint::WHITE, Font::Huge),
        (r.y + 36 + Font::Huge.height(), day.as_str(), DARK.text, Font::Large),
    ];
    let mut end = r.x;
    for (y, text, color, font) in lines {
        c.text(r.x + 2, y + 2, text, paint::BLACK, font);
        let e = c.text(r.x, y, text, color, font);
        if font == Font::Huge {
            end = e;
        }
    }
    c.fill(Rect::new(r.x + 2, r.y + 28 + Font::Huge.height(), (end - r.x).max(40), 2), DARK.accent);
    // A status line, as on a heads-up display.
    let y = r.y + 46 + Font::Huge.height() + Font::Large.height();
    c.disc((r.x + 6) * 16, (y + 8) * 16, 4 * 16, DARK.teal);
    c.ring(r.x + 6, y + 8, 6, 7, 0, 3600, (DARK.teal, DARK.teal), 90);
    c.text(r.x + 19, y + 1, tr("All systems online"), paint::BLACK, Font::Small);
    c.text(r.x + 18, y, tr("All systems online"), DARK.teal, Font::Small);
}

/// Machines shown at once; the rest is counted.
const MACHINES: usize = 8;
const MACHINE_H: i32 = 26;

/// Where the team goes: under the clock.
pub fn team_area(w: i32, h: i32, top: i32) -> Option<Rect> {
    let clock = clock_area(w, h, top)?;
    Some(Rect::new(clock.x, clock.bottom() + 24, 300, 24 + (MACHINES as i32 + 1) * MACHINE_H))
}

/// The machines of the team with how busy each is, on the wallpaper.
pub fn draw_team(ui: &mut Ui, r: Rect, team: &[crate::AgentRow]) {
    if team.is_empty() {
        return;
    }
    let c = &mut ui.canvas;
    c.text(r.x + 1, r.y + 1, tr("Team"), paint::BLACK, Font::Bold);
    c.text(r.x, r.y, tr("Team"), DARK.cyan, Font::Bold);
    for (i, m) in team.iter().take(MACHINES).enumerate() {
        let y = r.y + 24 + i as i32 * MACHINE_H;
        let color = if m.busy { DARK.accent } else { DARK.teal };
        c.disc((r.x + 6) * 16, (y + 8) * 16, 4 * 16, color);
        if m.thinks {
            // A halo around machines with a language model.
            c.ring(r.x + 6, y + 8, 6, 8, 0, 3600, (DARK.violet, DARK.violet), 220);
        }
        let name = Font::Small.fit(&m.name, 118);
        c.text(r.x + 21, y + 1, &name, paint::BLACK, Font::Small);
        c.text(r.x + 20, y, &name, if i == 0 { paint::WHITE } else { DARK.text }, Font::Small);
        let bar = Rect::new(r.x + 145, y + 6, 90, 5);
        c.round_tint(bar, 2, paint::WHITE, 34);
        let used = bar.w * m.load.min(100) as i32 / 100;
        if used > 0 {
            c.round(Rect::new(bar.x, bar.y, used.max(5), bar.h), 2, color);
        }
        c.text(bar.right() + 10, y, &format!("{}%", m.load), DARK.dim, Font::Small);
    }
    if team.len() > MACHINES {
        let more = format!("+{}", team.len() - MACHINES);
        c.text(r.x + 20, r.y + 24 + MACHINES as i32 * MACHINE_H, &more, DARK.dim, Font::Small);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_messages_become_cards_that_expire() {
        let mut t = Toasts::default();
        assert!(t.take("[job 3] done hello.exe exited with 0", 1000));
        assert!(t.take("[job 4] failed peek.exe: page fault at 0x140001000", 1500));
        assert!(!t.take("[job 5] started", 1500), "only ends make cards");
        assert!(!t.take("[app 3] Hello", 1500));
        assert_eq!(t.list[0].title, "Job 3 finished");
        assert_eq!(t.list[1].body, "peek.exe: page fault at 0x140001000");
        for n in 6..10 {
            t.take(&format!("[job {n}] stopped"), 2000);
        }
        assert_eq!(t.list.len(), MOST);
        assert_eq!(t.list[0].title, "Job 7 was stopped", "the oldest go first");
        assert!(!t.expire(7999));
        assert!(t.expire(8000));
        assert!(t.list.is_empty());
    }

    #[test]
    fn greeting_follows_the_hour() {
        let at = |h: u64| crate::seconds(2026, 12, 20, h * 3600);
        assert_eq!(greeting(at(8)), "Good morning");
        assert_eq!(greeting(at(13)), "Good afternoon");
        assert_eq!(greeting(at(23)), "Good evening");
        assert_eq!(day_and_time(at(9)).1, "09:00");
    }
}
