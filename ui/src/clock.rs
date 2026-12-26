//! The clock with its stopwatch, and the calendar.

use crate::theme::theme;
use crate::canvas::{Font, Rect};
use crate::desktop::{Action, Ui};
use crate::Stats;
use alloc::format;
pub use sh::time::{date, seconds};
use sh::time::{DAYS, MONTHS};

pub struct Clock {
    /// Time measured before the last start, and when that was. In milliseconds.
    before: u64,
    started: Option<u64>,
}

impl Clock {
    pub fn new() -> Self {
        Clock { before: 0, started: None }
    }

    pub fn running(&self) -> bool {
        self.started.is_some()
    }

    pub fn click(&mut self, action: Action, now: &Stats) {
        match (action, self.started) {
            (Action::StartWatch, None) => self.started = Some(now.uptime_ms),
            (Action::StartWatch, Some(start)) => {
                self.before += now.uptime_ms.saturating_sub(start);
                self.started = None;
            }
            (Action::ResetWatch, _) => *self = Self::new(),
            _ => {}
        }
    }

    pub fn draw(&self, ui: &mut Ui, area: Rect, now: &Stats) {
        let r = area.inset(20);
        let t = date(now.time);

        let radius = (r.h.min(r.w / 2) / 2).min(150);
        let (cx, cy) = ((r.x + radius) * 16, (r.y + r.h / 2) * 16);
        let size = radius * 16;
        ui.canvas.disc(cx, cy, size, theme().line);
        ui.canvas.disc(cx, cy, size - 32, theme().well);
        // A point on the face. `turn` is in 1/3600ths of a full turn.
        let at = |turn: u64, percent: i32| {
            let a = turn as f32 * core::f32::consts::TAU / 3600.0;
            let long = (size * percent / 100) as f32;
            (cx + (libm::sinf(a) * long) as i32, cy - (libm::cosf(a) * long) as i32)
        };
        for i in 0..12 {
            let main = i % 3 == 0;
            let (from, width, color) = if main { (78, 48, theme().text) } else { (84, 28, theme().dim) };
            ui.canvas.line(at(i * 300, from), at(i * 300, 90), width, color);
        }
        ui.canvas.line((cx, cy), at((t.hour % 12 * 60 + t.minute) * 5, 50), 92, theme().text);
        ui.canvas.line((cx, cy), at(t.minute * 60 + t.second, 74), 60, theme().text);
        ui.canvas.line((cx, cy), at(t.second * 60, 82), 26, theme().accent);
        ui.canvas.disc(cx, cy, 80, theme().accent);

        let x = r.x + 2 * radius + 32;
        let room = r.right() - x;
        let time = format!("{:02}:{:02}", t.hour, t.minute);
        let end = ui.canvas.text(x, r.y, &time, theme().text, Font::Huge);
        ui.canvas.text(end + 8, r.y + 16, &format!("{:02}", t.second), theme().dim, Font::Large);
        let day = if crate::arabic::on() {
            let ar = crate::arabic::MONTHS[t.month as usize - 1];
            crate::arabic::digits(&format!("{}، {} {} {}", crate::arabic::DAYS[t.weekday % 7], t.day, ar, t.year))
        } else {
            format!("{}, {} {} {}", DAYS[t.weekday], t.day, MONTHS[t.month as usize - 1], t.year)
        };
        ui.canvas.text(x, r.y + 56, &Font::Regular.fit(&day, room), theme().dim, Font::Regular);
        // The Hijri date, which Arabic users live by as well.
        let (hy, hm, hd) = crate::arabic::hijri(t.year as i32, t.month as u32, t.day as u32);
        let hijri = if crate::arabic::on() {
            crate::arabic::digits(&format!("{} {} {} هـ", hd, crate::arabic::HIJRI_MONTHS[hm as usize - 1], hy))
        } else {
            format!("{hd} {} {hy} AH", crate::arabic::HIJRI_MONTHS[hm as usize - 1])
        };
        ui.canvas.text(x, r.y + 74, &Font::Small.fit(&hijri, room), theme().accent, Font::Small);

        let card = Rect::new(x, r.y + 98, room, 132);
        ui.canvas.round(card, 10, theme().card);
        ui.canvas.text(card.x + 16, card.y + 14, crate::arabic::tr("Stopwatch"), theme().dim, Font::Small);
        let ms = self.before + self.started.map_or(0, |s| now.uptime_ms.saturating_sub(s));
        let text = format!("{}:{:02}.{}", ms / 60000, ms / 1000 % 60, ms / 100 % 10);
        ui.canvas.text(card.x + 16, card.y + 38, &text, theme().text, Font::Large);
        let b = Rect::new(card.x + 16, card.bottom() - 48, 88, 32);
        ui.button(b, crate::arabic::tr(if self.running() { "Stop" } else { "Start" }), Action::StartWatch, !self.running());
        ui.button(Rect::new(b.right() + 8, b.y, 88, 32), crate::arabic::tr("Reset"), Action::ResetWatch, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stopwatch_can_pause() {
        let at = |uptime_ms| Stats { uptime_ms, ..Stats::default() };
        let mut c = Clock::new();
        c.click(Action::StartWatch, &at(1000));
        c.click(Action::StartWatch, &at(3500));
        c.click(Action::StartWatch, &at(9000));
        c.click(Action::StartWatch, &at(9500));
        assert_eq!((c.before, c.running()), (3000, false));
    }
}
