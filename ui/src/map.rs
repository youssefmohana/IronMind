//! The Swarm Map: the machines of the team as hexagons, this one in the middle. Choose
//! some and type: the command goes to all of them.

use crate::arabic::tr;
use crate::canvas::{mix, Canvas, Color, Font, Rect};
use crate::deck::tail;
use crate::desktop::{Action, Ui};
use crate::theme::theme;
use crate::{AgentRow, Key};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Default)]
pub struct Map {
    at: usize,
    /// Names of the chosen machines. None means all others.
    chosen: Vec<String>,
    input: String,
}

/// The place of cell `n` on a grid of hexagons, counted in rings from the middle, as
/// steps to the right (in halves) and down.
fn spiral(n: usize) -> (i32, i32) {
    if n == 0 {
        return (0, 0);
    }
    let mut ring = 1;
    let mut first = 1;
    while n >= first + 6 * ring {
        first += 6 * ring;
        ring += 1;
    }
    let (side, step) = ((n - first) / ring, ((n - first) % ring) as i32);
    let ring = ring as i32;
    // From each corner along the edge to the next one.
    let corners = [(1, -1), (2, 0), (1, 1), (-1, 1), (-2, 0), (-1, -1)];
    let (a, b) = (corners[side], corners[(side + 1) % 6]);
    (a.0 * (ring - step) + b.0 * step, a.1 * (ring - step) + b.1 * step)
}

/// A hexagon with a corner on top, filled from below up to `level` of 100.
fn hexagon(c: &mut Canvas, (cx, cy): (i32, i32), r: i32, ground: Color, fill: Color, level: i32) {
    let surface = cy + r - 2 * r * level / 100;
    for y in cy - r..cy + r {
        let dy = (y - cy).abs();
        let half = if dy <= r / 2 { r * 887 / 1024 } else { (r - dy) * 1774 / 1024 };
        c.fill(Rect::new(cx - half, y, 2 * half, 1), if y >= surface { fill } else { ground });
    }
}

fn outline(c: &mut Canvas, (cx, cy): (i32, i32), r: i32, width: i32, color: Color) {
    let half = r * 887 / 1024;
    let p = [(0, -r), (half, -r / 2), (half, r / 2), (0, r), (-half, r / 2), (-half, -r / 2)].map(|(x, y)| ((cx + x) * 16, (cy + y) * 16));
    for k in 0..6 {
        c.line(p[k], p[(k + 1) % 6], width, color);
    }
}

impl Map {
    /// Returns a command for the shell.
    pub fn key(&mut self, key: Key, team: &[AgentRow]) -> Option<String> {
        let last = team.len().saturating_sub(1);
        match key {
            Key::Char(' ') if self.input.is_empty() => self.toggle(team),
            Key::Char(c) if !c.is_control() && self.input.len() < 500 => self.input.push(c),
            Key::Backspace => drop(self.input.pop()),
            Key::Escape if self.input.is_empty() => self.chosen.clear(),
            Key::Escape => self.input.clear(),
            Key::Right | Key::Down | Key::Tab => self.at = if self.at < last { self.at + 1 } else { 0 },
            Key::Left | Key::Up => self.at = if self.at > 0 { self.at - 1 } else { last },
            Key::Enter if !self.input.trim().is_empty() => {
                let what = core::mem::take(&mut self.input);
                self.chosen.retain(|n| team.iter().any(|m| m.name == *n));
                if self.chosen.is_empty() {
                    return Some(format!("tell all {}", what.trim()));
                }
                let each: Vec<String> = self.chosen.iter().map(|n| format!("tell {n} {}", what.trim())).collect();
                return Some(each.join("; "));
            }
            _ => {}
        }
        None
    }

    fn toggle(&mut self, team: &[AgentRow]) {
        // This machine has its own terminal.
        let Some(m) = team.get(self.at).filter(|_| self.at > 0) else { return };
        match self.chosen.iter().position(|n| *n == m.name) {
            Some(i) => drop(self.chosen.remove(i)),
            None => self.chosen.push(m.name.clone()),
        }
    }

    pub fn click(&mut self, action: Action, team: &[AgentRow]) {
        if let Action::Card(i) = action {
            self.at = i;
            self.toggle(team);
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool, team: &[AgentRow]) {
        let r = area.inset(14);
        self.at = self.at.min(team.len().saturating_sub(1));
        if team.len() < 2 {
            ui.canvas.text(r.x, r.y, tr("No other machine is in the team yet."), theme().text, Font::Bold);
            ui.canvas.text(r.x, r.y + 24, tr("On each machine type: team join <secret>"), theme().dim, Font::Regular);
            return;
        }
        let cores: u32 = team.iter().map(|m| m.cores as u32).sum();
        ui.canvas.text(r.x, r.y, &format!("{} {} \u{b7} {cores} {}", team.len(), tr("machines"), tr("processor cores")), theme().text, Font::Bold);

        let field = Rect::new(r.x, r.bottom() - 34, r.w, 34);
        ui.canvas.round(field, 6, theme().well);
        ui.canvas.outline(field, 6, theme().faint, 256);
        let to = if self.chosen.is_empty() { String::from(tr("all others")) } else { self.chosen.join(", ") };
        let end = ui.canvas.text(field.x + 12, field.y + 9, &Font::Bold.fit(&format!("{to} \u{276f}"), field.w / 2), theme().accent, Font::Bold);
        let end = ui.canvas.text(end + 8, field.y + 9, tail(&self.input, field.right() - end - 30), theme().text, Font::Regular);
        if self.input.is_empty() {
            ui.canvas.text(end + 6, field.y + 9, &Font::Regular.fit(tr("a command; Space chooses machines"), field.right() - end - 12), theme().dim, Font::Regular);
        }
        if focused {
            ui.canvas.fill(Rect::new(end + 1, field.y + 9, 2, 16), theme().accent);
        }

        let view = Rect::new(r.x, r.y + 26, r.w, field.y - r.y - 34);
        let places: Vec<(i32, i32)> = (0..team.len()).map(spiral).collect();
        let rings = places.iter().map(|p| p.1.abs()).max().unwrap_or(0).max(1);
        // The names go under the hexagons.
        let radius = ((view.h / (2 * rings + 1) - 18) * 4 / 7).min(view.w * 4 / 7 / (2 * rings + 1)).clamp(10, 46);
        let step = ((radius * 887 / 1024 + 6).max(if radius > 20 { 44 } else { 0 }), radius * 3 / 2 + 18);
        let (mx, my) = (view.x + view.w / 2, view.y + view.h / 2 - 8);
        for (i, (m, (x, y))) in team.iter().zip(places).enumerate() {
            let at = (mx + x * step.0, my + y * step.1);
            let fill = mix(theme().card, if m.busy { theme().accent } else { theme().teal }, 150);
            hexagon(&mut ui.canvas, at, radius, theme().card, fill, m.load.min(100) as i32);
            let chosen = self.chosen.contains(&m.name);
            let (color, width) = if chosen { (theme().accent, 48) } else if i == self.at { (theme().cyan, 40) } else { (theme().faint, 20) };
            outline(&mut ui.canvas, at, radius, width, color);
            if m.thinks {
                ui.canvas.disc(at.0 * 16, (at.1 - radius / 2) * 16, 4 * 16, theme().cyan);
            }
            if radius > 20 {
                ui.canvas.text_center(at.0, at.1 - 6, &format!("{}%", m.load), theme().text, Font::Small);
            }
            let name = Font::Small.fit(&m.name, 2 * step.0 - 4);
            ui.canvas.text_center(at.0, at.1 + radius + 2, &name, if i == 0 { theme().accent } else { theme().text }, Font::Small);
            ui.hit(Rect::new(at.0 - radius, at.1 - radius, 2 * radius, 2 * radius), Action::Card(i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machines_lie_in_rings_around_the_first() {
        let places: Vec<_> = (0..64).map(spiral).collect();
        for (i, a) in places.iter().enumerate() {
            assert!(!places[..i].contains(a), "{i} at {a:?} twice");
            assert_eq!((a.0 + a.1).rem_euclid(2), 0, "on the grid");
            let ring = a.1.abs().max((a.0.abs() + a.1.abs()) / 2);
            assert_eq!(ring, [1, 7, 19, 37, 61].iter().filter(|n| i >= **n).count() as i32);
        }
    }

    #[test]
    fn commands_go_to_the_chosen_machines() {
        let team: Vec<AgentRow> = ["me", "a", "b"].map(|n| AgentRow { name: n.into(), ..Default::default() }).into();
        let mut m = Map::default();
        let say = |m: &mut Map| {
            m.key(Key::Char('l'), &team);
            m.key(Key::Char('s'), &team);
            m.key(Key::Enter, &team)
        };
        assert_eq!(say(&mut m).unwrap(), "tell all ls");
        m.key(Key::Right, &team);
        m.key(Key::Char(' '), &team);
        assert_eq!(say(&mut m).unwrap(), "tell a ls");
        m.click(Action::Card(2), &team);
        assert_eq!(say(&mut m).unwrap(), "tell a ls; tell b ls");
        m.click(Action::Card(0), &team);
        assert_eq!(m.chosen.len(), 2, "not this machine");
        assert_eq!(m.key(Key::Enter, &team), None);
    }
}
