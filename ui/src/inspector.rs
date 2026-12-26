//! The Apps window: what is installed, and what each app that ran was allowed and did.

use crate::arabic::tr;
use crate::canvas::{Font, Rect};
use crate::desktop::{Action, Ui};
use crate::theme::theme;
use crate::{AppReport, Key, System};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

const ROW: i32 = 30;
const LINE: i32 = 18;
/// Folders of the system next to the apps.
const RESERVED: [&str; 3] = ["allowed", "data", "cache"];

#[derive(Default)]
pub struct Inspector {
    pub apps: Vec<String>,
    pub reports: Vec<AppReport>,
    at: usize,
}

impl Inspector {
    pub fn refresh(&mut self, sys: &impl System) {
        let list = sys.list("/apps").unwrap_or_default();
        self.apps = core::iter::once(String::from("hello")).chain(list.into_iter().filter(|f| f.dir && !RESERVED.contains(&f.name.as_str())).map(|f| f.name)).collect();
        self.reports = sys.reports();
        self.at = self.at.min(self.apps.len() - 1);
    }

    /// The command that starts the chosen app.
    pub fn key(&mut self, key: Key) -> Option<String> {
        match key {
            Key::Down | Key::Tab => self.at = (self.at + 1).min(self.apps.len().saturating_sub(1)),
            Key::Up => self.at = self.at.saturating_sub(1),
            Key::Enter => return self.apps.get(self.at).map(|a| format!("app {a}")),
            _ => {}
        }
        None
    }

    pub fn click(&mut self, action: Action) -> Option<String> {
        match action {
            Action::Row(i) if i == self.at => self.key(Key::Enter),
            Action::Row(i) => {
                self.at = i;
                None
            }
            Action::Play => self.key(Key::Enter),
            _ => None,
        }
    }

    pub fn draw(&self, ui: &mut Ui, area: Rect, focused: bool) {
        let r = area.inset(14);
        let side = Rect::new(r.x, r.y, 170, r.h);
        ui.canvas.text(side.x, side.y, tr("Installed"), theme().text, Font::Bold);
        for (i, name) in self.apps.iter().enumerate() {
            let row = Rect::new(side.x, side.y + 26 + i as i32 * ROW, side.w, ROW - 4);
            if row.bottom() > side.bottom() - 44 {
                break;
            }
            if i == self.at {
                ui.canvas.round(row, 6, theme().selected);
                if focused {
                    ui.canvas.outline(row, 6, theme().accent, 256);
                }
            }
            ui.canvas.text(row.x + 10, row.y + 5, &Font::Regular.fit(name, row.w - 20), theme().text, Font::Regular);
            ui.hit(row, Action::Row(i));
        }
        ui.button(Rect::new(side.x, side.bottom() - 34, 110, 32), "Start", Action::Play, true);

        let list = Rect::new(side.right() + 16, r.y, r.right() - side.right() - 16, r.h);
        ui.canvas.text(list.x, list.y, tr("What apps were allowed and did"), theme().text, Font::Bold);
        let mut y = list.y + 26;
        if self.reports.is_empty() {
            ui.canvas.text(list.x, y, tr("Nothing yet. Each app that runs shows up here."), theme().dim, Font::Regular);
        }
        for a in &self.reports {
            let calls = a.calls.len().min(8) as i32;
            let card = Rect::new(list.x, y, list.w, 40 + (a.rights.len() as i32 + calls) * LINE + 8);
            if card.y >= list.bottom() {
                break;
            }
            ui.canvas.round(card, 10, theme().card);
            let state = if a.active { tr("running") } else { tr("ended") };
            let title = format!("{} \u{b7} {} \u{b7} {} \u{b7} job {}", a.app, a.user, state, a.job);
            ui.canvas.text(card.x + 12, card.y + 10, &Font::Bold.fit(&title, card.w - 110), theme().text, Font::Bold);
            if a.active {
                ui.button(Rect::new(card.right() - 82, card.y + 7, 70, 26), "Stop", Action::Kill(a.job), false);
            }
            y += 38;
            let room = card.w - 24;
            for (what, yes) in &a.rights {
                // A sign and a word, not only a colour.
                let (sign, color) = if *yes { ("+ may", theme().teal) } else { ("- may not", theme().red) };
                ui.canvas.text(card.x + 12, y, &Font::Regular.fit(&format!("{sign} {what}"), room), color, Font::Regular);
                y += LINE;
            }
            let mut most: Vec<_> = a.calls.iter().collect();
            most.sort_by_key(|c| (c.2 == 0, u64::MAX - c.1));
            for (name, count, refused) in most.into_iter().take(calls as usize) {
                let text = if *refused > 0 { format!("{name}  {count}, {refused} refused") } else { format!("{name}  {count}") };
                ui.canvas.text(card.x + 12, y, &Font::Regular.fit(&text, room), if *refused > 0 { theme().warn } else { theme().dim }, Font::Regular);
                y += LINE;
            }
            y += 20;
        }
    }
}
