//! Windows of sandboxed apps, and the question whether one may do something. The
//! desktop draws the question over everything, so no app can imitate or cover it.

use super::*;
use crate::{Allow, GUESTS};

/// Keys meant for something else must not answer a question that just came up.
const CALM_MS: u64 = 500;

pub(super) const WINDOWS: [App; GUESTS] = [App::Guest1, App::Guest2, App::Guest3, App::Guest4];

/// A question on the screen: since when, and which answer has the focus.
pub(super) struct Asking {
    question: Question,
    since: u64,
    chosen: usize,
}

const ANSWERS: [(&str, Allow); 3] = [("Not now", Allow::No), ("Allow once", Allow::Once), ("Always", Allow::Always)];

pub(super) fn question_area(w: i32, h: i32) -> Rect {
    let (cw, ch) = (480.min(w - 20), 220);
    Rect::new((w - cw) / 2, (h - ch) / 2, cw, ch)
}

impl<S: System> Desktop<S> {
    pub(super) fn slot(app: App) -> Option<usize> {
        WINDOWS.iter().position(|a| *a == app)
    }

    /// Look at what apps show and ask. Call when there is news of them.
    pub fn follow_guests(&mut self) {
        let before = self.scene();
        let now = self.snapshot.stats.uptime_ms;
        let open = self.sys.guests();
        for i in 0..GUESTS {
            if self.guests[i].job != 0 && !open.iter().any(|g| g.0 == self.guests[i].job) {
                self.guests[i] = Panel::default();
                self.hide(WINDOWS[i], Shown::Closed);
            }
        }
        for (job, version) in open {
            let known = self.guests.iter().position(|g| g.job == job);
            let Some(i) = known.or_else(|| self.guests.iter().position(|g| g.job == 0)) else { continue };
            self.guests[i].tick(now);
            if self.guests[i].is(job, version) {
                continue;
            }
            let list = self.sys.guest_list(job);
            self.guests[i].take(job, version, &list);
            self.touched.push(WINDOWS[i]);
            if known.is_none() && self.guests[i].job == job {
                self.raise(WINDOWS[i]);
            }
        }
        self.rearranged(before);
        let next = self.sys.questions().into_iter().next();
        if next.as_ref().map(|q| q.id) != self.asking.as_ref().map(|a| a.question.id) {
            // The time in the snapshot is a little old.
            let since = self.sys.stats().uptime_ms;
            self.asking = next.map(|question| Asking { question, since, chosen: 0 });
            self.dirty = true;
        }
    }

    pub(super) fn close_guest(&mut self, app: App) {
        if let Some(i) = Self::slot(app) {
            let job = core::mem::take(&mut self.guests[i]).job;
            if job != 0 {
                self.sys.guest_event(job, ::panel::Event::Close.encode());
            }
        }
    }

    pub(super) fn answer(&mut self, i: usize) {
        let calm = self.sys.stats().uptime_ms;
        if let Some(a) = self.asking.take_if(|a| calm >= a.since + CALM_MS) {
            // It can be over already: then there is nothing to say.
            let _ = self.sys.answer(a.question.id, ANSWERS[i].1);
            self.dirty = true;
            self.follow_guests();
        }
    }

    /// While a question is on the screen, keys are for it.
    pub(super) fn question_key(&mut self, k: Key) -> bool {
        let Some(a) = &mut self.asking else { return false };
        let n = ANSWERS.len();
        match k {
            Key::Left => a.chosen = (a.chosen + n - 1) % n,
            Key::Right | Key::Tab => a.chosen = (a.chosen + 1) % n,
            Key::Escape => self.answer(0),
            Key::Enter => {
                let i = a.chosen;
                self.answer(i);
            }
            _ => {}
        }
        self.dirty = true;
        true
    }

    pub(super) fn draw_question(&mut self) {
        let Some(a) = &self.asking else { return };
        let ui = &mut self.ui;
        let screen = ui.canvas.bounds();
        ui.canvas.tint(screen, DARK.well, 140);
        // Nothing below can be clicked.
        ui.hit(screen, Action::Focus);
        let r = question_area(screen.w, screen.h);
        let q = &a.question;
        ui.canvas.shadow(r, 30, 200);
        ui.canvas.round(r, 14, theme().panel);
        ui.canvas.outline(r, 14, if q.direct { theme().red } else { theme().hold }, 220);
        let inner = r.inset(20);
        let title = format!("{}: {}", q.app, crate::arabic::tr("may this app do that?"));
        ui.canvas.text(inner.x, inner.y, &Font::Bold.fit(&title, inner.w), theme().text, Font::Bold);
        let mut lines = Vec::new();
        crate::chat::wrap(&format!("{} {}", crate::arabic::tr("It wants to"), q.wants), Font::Regular, inner.w, &mut lines);
        lines.resize(lines.len().min(4), String::new());
        let mut y = inner.y + 30;
        for l in &lines {
            ui.canvas.text(inner.x, y, l, theme().text, Font::Regular);
            y += 19;
        }
        let why = if q.why.is_empty() { String::from(crate::arabic::tr("Its author gives no reason.")) } else { format!("{} \"{}\"", crate::arabic::tr("Its author says:"), q.why) };
        ui.canvas.text(inner.x, y + 8, &Font::Regular.fit(&why, inner.w), theme().dim, Font::Regular);
        let wide = (inner.w - 20) / 3;
        for (i, (label, _)) in ANSWERS.iter().enumerate() {
            let b = Rect::new(inner.x + i as i32 * (wide + 10), inner.bottom() - 34, wide, 34);
            ui.button(b, label, Action::Answer(i), false);
            if a.chosen == i {
                ui.canvas.outline(b, 7, theme().accent, 256);
            }
        }
    }
}
