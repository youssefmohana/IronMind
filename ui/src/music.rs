//! The music player. It computes the sound of old melodies itself, with whole
//! numbers only, because the kernel has no hardware floating point.

use crate::theme::{paint, theme};
use crate::canvas::{mix, Font, Rect};
use crate::desktop::{Action, Ui};
use crate::{Key, System};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

struct Song {
    title: &'static str,
    composer: &'static str,
    /// Steps per minute. Notes last for a number of steps.
    speed: u32,
    colors: (u32, u32),
    /// Melody and bass: a note such as `F#4`, or `-` for silence. `:3` means
    /// three steps long instead of one.
    parts: [&'static str; 2],
}

const SONGS: [Song; 5] = [
    Song {
        title: "Ode to Joy",
        composer: "Ludwig van Beethoven",
        speed: 264,
        colors: paint::COVERS[0],
        parts: [
            "E4:2 E4:2 F4:2 G4:2 G4:2 F4:2 E4:2 D4:2 C4:2 C4:2 D4:2 E4:2 E4:3 D4 D4:4 \
             E4:2 E4:2 F4:2 G4:2 G4:2 F4:2 E4:2 D4:2 C4:2 C4:2 D4:2 E4:2 D4:3 C4 C4:4 \
             D4:2 D4:2 E4:2 C4:2 D4:2 E4 F4 E4:2 C4:2 D4:2 E4 F4 E4:2 D4:2 C4:2 D4:2 G3:4 \
             E4:2 E4:2 F4:2 G4:2 G4:2 F4:2 E4:2 D4:2 C4:2 C4:2 D4:2 E4:2 D4:3 C4 C4:4",
            "C3:4 G3:4 C3:4 G2:4 C3:4 G2:4 C3:4 G2:4 \
             C3:4 G3:4 C3:4 G2:4 C3:4 G2:4 G2:4 C3:4 \
             G2:4 C3:4 G2:4 C3:4 G2:4 E3:4 A2:4 G2:4 \
             C3:4 G3:4 C3:4 G2:4 C3:4 G2:4 G2:4 C3:4",
        ],
    },
    Song {
        title: "F\u{fc}r Elise",
        composer: "Ludwig van Beethoven",
        speed: 380,
        colors: paint::COVERS[1],
        parts: [
            "E5 D#5 E5 D#5 E5 B4 D5 C5 A4:2 - C4 E4 A4 B4:2 - E4 G#4 B4 C5:2 - E4 E5 D#5 \
             E5 D#5 E5 B4 D5 C5 A4:2 - C4 E4 A4 B4:2 - E4 C5 B4 A4:4 \
             E5 D#5 E5 D#5 E5 B4 D5 C5 A4:2 - C4 E4 A4 B4:2 - E4 G#4 B4 C5:2 - E4 E5 D#5 \
             E5 D#5 E5 B4 D5 C5 A4:2 - C4 E4 A4 B4:2 - E4 C5 B4 A4:4",
            "-:2 -:6 A2 E3 A3 -:3 E2 E3 G#3 -:3 A2 E3 A3 -:3 \
             -:6 A2 E3 A3 -:3 E2 E3 G#3 -:3 A2 E3 A3 - \
             -:2 -:6 A2 E3 A3 -:3 E2 E3 G#3 -:3 A2 E3 A3 -:3 \
             -:6 A2 E3 A3 -:3 E2 E3 G#3 -:3 A2 E3 A3 -",
        ],
    },
    Song {
        title: "Minuet in G",
        composer: "Christian Petzold",
        speed: 250,
        colors: paint::COVERS[2],
        parts: [
            "D5:2 G4 A4 B4 C5 D5:2 G4:2 G4:2 E5:2 C5 D5 E5 F#5 G5:2 G4:2 G4:2 \
             C5:2 D5 C5 B4 A4 B4:2 C5 B4 A4 G4 F#4:2 G4 A4 B4 G4 A4:6 \
             D5:2 G4 A4 B4 C5 D5:2 G4:2 G4:2 E5:2 C5 D5 E5 F#5 G5:2 G4:2 G4:2 \
             C5:2 D5 C5 B4 A4 B4:2 C5 B4 A4 G4 A4:2 B4 A4 G4 F#4 G4:6",
            "G3:4 A3:2 B3:6 C4:6 B3:6 A3:6 G3:6 D4:2 B3:2 G3:2 D4:2 D3 C4 B3 A3 \
             B3:4 A3:2 G3:2 B3:2 G3:2 C4:6 B3:2 C4 B3 A3 G3 A3:4 F#3:2 G3:4 B3:2 C4:2 D4:2 D3:2 G3:4 G2:2",
        ],
    },
    Song {
        title: "Canon in D",
        composer: "Johann Pachelbel",
        speed: 120,
        colors: paint::COVERS[3],
        parts: [
            "F#5:2 E5:2 D5:2 C#5:2 B4:2 A4:2 B4:2 C#5:2 D5:2 C#5:2 B4:2 A4:2 G4:2 F#4:2 G4:2 E4:2 \
             D4 F#4 A4 G4 F#4 D4 F#4 E4 D4 B3 D4 A4 G4 B4 A4 G4 \
             F#5:2 E5:2 D5:2 C#5:2 B4:2 A4:2 B4:2 C#5:2 D5:4",
            "D3:2 A2:2 B2:2 F#2:2 G2:2 D2:2 G2:2 A2:2 D3:2 A2:2 B2:2 F#2:2 G2:2 D2:2 G2:2 A2:2 \
             D3:2 A2:2 B2:2 F#2:2 G2:2 D2:2 G2:2 A2:2 \
             D3:2 A2:2 B2:2 F#2:2 G2:2 D2:2 G2:2 A2:2 D3:4",
        ],
    },
    Song {
        title: "Twinkle, Twinkle",
        composer: "Traditional",
        speed: 130,
        colors: paint::COVERS[4],
        parts: [
            "C4 C4 G4 G4 A4 A4 G4:2 F4 F4 E4 E4 D4 D4 C4:2 \
             G4 G4 F4 F4 E4 E4 D4:2 G4 G4 F4 F4 E4 E4 D4:2 \
             C4 C4 G4 G4 A4 A4 G4:2 F4 F4 E4 E4 D4 D4 C4:2",
            "C3:2 E3:2 F3:2 C3:2 D3:2 C3:2 G2:2 C3:2 \
             C3:2 D3:2 C3:2 G2:2 C3:2 D3:2 C3:2 G2:2 \
             C3:2 E3:2 F3:2 C3:2 D3:2 C3:2 G2:2 C3:2",
        ],
    },
];

/// (note, steps). The note counts half tones, with 69 for A4. 0 is silence.
fn parse(part: &str) -> impl Iterator<Item = (u8, u32)> + '_ {
    part.split_whitespace().map(|word| {
        let (name, steps) = word.split_once(':').unwrap_or((word, "1"));
        let b = name.as_bytes();
        let base = match b[0] {
            b'C' => 0,
            b'D' => 2,
            b'E' => 4,
            b'F' => 5,
            b'G' => 7,
            b'A' => 9,
            b'B' => 11,
            _ => return (0, steps.parse().unwrap_or(1)),
        };
        let sharp = (b[1] == b'#') as u8;
        (12 * (b[b.len() - 1] - b'0' + 1) + base + sharp, steps.parse().unwrap_or(1))
    })
}

/// Thousandths of a hertz.
fn frequency(note: u8) -> u64 {
    // The octave from C9 to B9. Each octave below has half of it.
    const TOP: [u64; 12] = [
        8_372_018, 8_869_844, 9_397_273, 9_956_063, 10_548_082, 11_175_303, 11_839_822, 12_543_854, 13_289_750,
        14_080_000, 14_917_240, 15_804_266,
    ];
    TOP[note as usize % 12] >> (10 - (note as u32 / 12).min(10))
}

/// Loudness of the note and of the tones above it, in 1/128ths.
const TONES: [i32; 4] = [72, 32, 16, 8];
/// Loudest a note starts, where 1 << 16 is the loudest sample.
const LOUD: i32 = 22000;
pub const BANDS: usize = 24;

/// One sounding note.
#[derive(Clone, Copy, Default)]
struct Voice {
    note: u8,
    /// Position in the wave. The whole range is one wave.
    phase: u32,
    step: u32,
    level: i32,
    /// Still getting louder.
    rising: bool,
    ended: bool,
}

pub struct Music {
    song: usize,
    pub playing: bool,
    /// Percent.
    volume: i32,
    /// One wave of the instrument.
    wave: Vec<i32>,
    /// Notes of both parts, as (start, end, note) in steps.
    notes: [Vec<(u32, u32, u8)>; 2],
    /// The next note of each part.
    next: [usize; 2],
    /// Two voices for each part: the current note, and the one before fading out.
    voices: [[Voice; 2]; 2],
    /// Samples played of this song, and samples per second.
    at: u64,
    rate: u32,
    /// Computed but not heard yet: samples, and then song, position and tones.
    ahead: VecDeque<(usize, usize, u64, [i32; BANDS])>,
    /// Song and position that can be heard now.
    heard: (usize, u64),
    bars: [i32; BANDS],
    volume_bar: Rect,
}

impl Music {
    pub fn new() -> Self {
        let wave = |i: i32| {
            let sum: f32 = (0..TONES.len())
                .map(|k| libm::sinf(i as f32 * (k + 1) as f32 * core::f32::consts::TAU / 256.0) * TONES[k] as f32)
                .sum();
            (sum * 256.0) as i32 // up to 32768
        };
        let mut m = Music {
            song: 0,
            playing: false,
            volume: 70,
            wave: (0..256).map(wave).collect(),
            notes: [Vec::new(), Vec::new()],
            next: [0; 2],
            voices: Default::default(),
            at: 0,
            rate: 22050,
            ahead: VecDeque::new(),
            heard: (0, 0),
            bars: [0; BANDS],
            volume_bar: Rect::default(),
        };
        m.choose(0);
        m
    }

    /// Go to the start of a song.
    fn choose(&mut self, song: usize) {
        self.song = song;
        for (part, notes) in SONGS[song].parts.iter().zip(&mut self.notes) {
            let mut at = 0;
            *notes = parse(part)
                .map(|(note, steps)| {
                    at += steps;
                    (at - steps, at, note)
                })
                .collect();
        }
        self.next = [0; 2];
        self.at = 0;
    }

    fn samples_per_step(&self) -> u64 {
        self.rate as u64 * 60 / SONGS[self.song].speed as u64
    }
    /// Samples in the song, with a moment of silence at the end.
    fn length(&self) -> u64 {
        let steps = self.notes.iter().filter_map(|n| n.last()).map(|n| n.1).max().unwrap_or(0);
        steps as u64 * self.samples_per_step() + self.rate as u64
    }

    /// Compute the next part of the sound.
    fn fill(&mut self, out: &mut [i16]) {
        let per_step = self.samples_per_step();
        let length = self.length();
        // Both parts can be loud at the same time, with a fading note each.
        let volume = self.volume * self.volume / 100;
        for block in out.chunks_mut(32) {
            if self.at >= length {
                self.choose((self.song + 1) % SONGS.len());
                return block.fill(0); // the rest is already silent
            }
            for part in 0..2 {
                let [now, before] = &mut self.voices[part];
                let next = self.notes[part].get(self.next[part]).copied();
                if let Some((_, _, note)) = next.filter(|n| n.0 as u64 * per_step <= self.at) {
                    self.next[part] += 1;
                    (*before, now.ended) = (*now, true);
                    before.ended = true;
                    if note > 0 {
                        let step = (frequency(note) << 32) / (self.rate as u64 * 1000);
                        *now = Voice { note, phase: 0, step: step as u32, level: 0, rising: true, ended: false };
                    } else {
                        now.level = 0;
                    }
                }
                // Let go of the last note too.
                now.ended |= next.is_none() && self.at + self.rate as u64 >= length;
            }
            block.fill(0);
            for (part, voices) in self.voices.iter_mut().enumerate() {
                let loud = if part == 0 { LOUD } else { LOUD * 3 / 4 };
                for v in voices.iter_mut().filter(|v| v.rising || v.level > 8) {
                    for s in block.iter_mut() {
                        v.phase = v.phase.wrapping_add(v.step);
                        let i = (v.phase >> 24) as usize;
                        let f = (v.phase >> 16 & 255) as i32;
                        let w = self.wave[i] + ((self.wave[(i + 1) & 255] - self.wave[i]) * f >> 8);
                        *s = s.saturating_add((((w * v.level) >> 16) * volume / 100) as i16);
                        if v.rising {
                            v.level += loud / 64;
                            v.rising = v.level < loud && !v.ended;
                        }
                    }
                    if !v.rising {
                        v.level -= if v.ended { v.level >> 3 } else { (v.level >> 8).max(1) };
                    }
                }
            }
            self.at += block.len() as u64;
        }
    }

    /// How loud each band is: the tones of every note that sounds.
    fn tones(&self) -> [i32; BANDS] {
        let mut bands = [0; BANDS];
        for v in self.voices.iter().flatten().filter(|v| v.note > 0) {
            for (k, tone) in TONES.iter().enumerate() {
                let half_tones = v.note as usize + [0, 12, 19, 24][k];
                let band = (half_tones.saturating_sub(34) * BANDS / 72).min(BANDS - 1);
                let height = v.level * tone / 128 * 100 / (LOUD * 9 / 16);
                for (b, level) in bands.iter_mut().enumerate() {
                    let away = b.abs_diff(band) as i32;
                    *level = (*level).max(height >> (away * 3 / 2).min(20));
                }
            }
        }
        bands
    }

    /// Give the sound card what it has room for.
    /// Whether the window looks different now. The bars fall for a while after the music.
    pub fn feed(&mut self, sys: &mut impl System) -> bool {
        let changes = self.playing || self.bars.iter().any(|b| *b != 0);
        let mut now = [0; BANDS];
        if self.playing {
            let waiting = sys.play(&mut |rate, out| {
                if rate != self.rate {
                    self.at = self.at * rate as u64 / self.rate as u64;
                    self.rate = rate;
                }
                out.fill(0);
                self.fill(out);
                self.ahead.push_back((out.len(), self.song, self.at, self.tones()));
            });
            // Show what is heard now, not what was just computed.
            let mut left: usize = self.ahead.iter().map(|a| a.0).sum();
            while left > waiting {
                let Some((samples, song, at, tones)) = self.ahead.pop_front() else { break };
                left -= samples;
                self.heard = (song, at);
                now = tones;
            }
        }
        for (bar, now) in self.bars.iter_mut().zip(now) {
            *bar = now.max(*bar * 3 / 4);
        }
        changes
    }

    pub fn stop(&mut self, sys: &mut impl System) {
        self.playing = false;
        sys.silence();
        // Go on later from what was heard last.
        self.ahead.clear();
        let (song, at) = self.heard;
        self.choose(song);
        self.at = at;
        self.voices = Default::default();
        for (next, notes) in self.next.iter_mut().zip(&self.notes) {
            let per_step = self.rate as u64 * 60 / SONGS[song].speed as u64;
            *next = notes.partition_point(|n| (n.0 as u64 * per_step) < at);
        }
    }

    fn start(&mut self, song: usize, sys: &mut impl System) {
        sys.silence();
        self.ahead.clear();
        self.heard = (song, 0);
        self.choose(song);
        self.voices = Default::default();
        self.playing = sys.sound_card().is_some();
        self.feed(sys);
    }

    fn change_volume(&mut self, percent: i32) {
        self.volume = percent.clamp(0, 100);
    }

    pub fn click(&mut self, action: Action, mouse: (i32, i32), sys: &mut impl System) {
        match action {
            Action::Song(i) if i < SONGS.len() => self.start(i, sys),
            Action::Play if self.playing => self.stop(sys),
            Action::Play => {
                self.playing = sys.sound_card().is_some();
                self.feed(sys);
            }
            Action::Next => self.start((self.song + 1) % SONGS.len(), sys),
            // Early in a song, go to the one before.
            Action::Previous if self.at < 3 * self.rate as u64 => {
                self.start((self.song + SONGS.len() - 1) % SONGS.len(), sys)
            }
            Action::Previous => self.start(self.song, sys),
            Action::Volume => self.change_volume((mouse.0 - self.volume_bar.x) * 100 / self.volume_bar.w.max(1)),
            _ => {}
        }
    }

    pub fn key(&mut self, key: Key, sys: &mut impl System) {
        let action = match key {
            Key::Char(' ') | Key::Enter => Action::Play,
            Key::Right => Action::Next,
            Key::Left => Action::Previous,
            Key::Up => return self.change_volume(self.volume + 5),
            Key::Down => return self.change_volume(self.volume - 5),
            _ => return,
        };
        self.click(action, (0, 0), sys);
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, card: Option<&str>) {
        let r = area.inset(16);
        let (playing, at) = self.heard;
        let song = &SONGS[playing];
        let list = Rect::new(r.right() - (r.w / 3).clamp(200, 250), r.y, (r.w / 3).clamp(200, 250), r.h);
        let left = Rect::new(r.x, r.y, list.x - r.x - 16, r.h);

        // Cover and title.
        let cover = Rect::new(left.x, left.y, 150, 150);
        draw_cover(ui, cover, 14, song.colors);
        note_sign(ui, cover.x + 75, cover.y + 75, 10, paint::WHITE);
        let x = cover.right() + 22;
        let room = left.right() - x;
        ui.canvas.text(x, cover.y + 8, "NOW PLAYING", theme().dim, Font::Small);
        ui.canvas.text(x, cover.y + 28, &Font::Large.fit(song.title, room), theme().text, Font::Large);
        ui.canvas.text(x, cover.y + 62, &Font::Regular.fit(song.composer, room), theme().dim, Font::Regular);
        let (dot, text) = match card {
            Some(name) => (theme().teal, format!("{name}, {} Hz", self.rate)),
            None => (theme().red, String::from("No sound card found")),
        };
        ui.canvas.disc(x * 16 + 64, (cover.y + 112) * 16, 64, dot);
        ui.canvas.text(x + 16, cover.y + 105, &Font::Small.fit(&text, room - 16), theme().dim, Font::Small);

        // Buttons at the bottom.
        let (cx, cy) = (left.x + left.w * 2 / 5, left.bottom() - 28);
        let round = |ui: &mut Ui, x: i32, radius: i32, action, primary: bool| {
            let color = match (primary, ui.hovers(action)) {
                (true, false) => theme().accent,
                (true, true) => theme().accent_hover,
                (false, false) => theme().button,
                (false, true) => theme().button_hover,
            };
            ui.canvas.disc(x * 16, cy * 16, radius * 16, color);
            ui.hit(Rect::new(x - radius, cy - radius, 2 * radius, 2 * radius), action);
        };
        round(ui, cx, 26, Action::Play, true);
        round(ui, cx - 62, 19, Action::Previous, false);
        round(ui, cx + 62, 19, Action::Next, false);
        if self.playing {
            ui.canvas.round(Rect::new(cx - 8, cy - 9, 5, 18), 2, paint::WHITE);
            ui.canvas.round(Rect::new(cx + 3, cy - 9, 5, 18), 2, paint::WHITE);
        } else {
            triangle(ui, cx + 1, cy, 9, 1);
        }
        for side in [-1, 1] {
            triangle(ui, cx + side * 61, cy, 7, side);
            ui.canvas.round(Rect::new(cx + side * 70 - 1, cy - 7, 3, 14), 1, paint::WHITE);
        }
        // Volume.
        let vx = cx + 104;
        let bar = Rect::new(vx + 18, cy - 2, (left.right() - vx - 24).clamp(20, 110), 4);
        note_sign(ui, vx + 4, cy, 2, theme().dim);
        self.volume_bar = bar;
        ui.canvas.round(bar, 2, theme().line);
        let filled = bar.w * self.volume / 100;
        ui.canvas.round(Rect::new(bar.x, bar.y, filled, 4), 2, theme().dim);
        ui.canvas.disc((bar.x + filled) * 16, cy * 16, 5 * 16, theme().text);
        ui.hit(Rect::new(bar.x - 6, cy - 12, bar.w + 12, 24), Action::Volume);

        // Progress.
        let line = Rect::new(left.x, cy - 48, left.w, 5);
        let time = |samples: u64| {
            let s = samples / self.rate as u64;
            format!("{}:{:02}", s / 60, s % 60)
        };
        ui.canvas.text(line.x, line.y - 20, &time(at), theme().dim, Font::Small);
        let total = time(self.length());
        ui.canvas.text(line.right() - Font::Small.width(&total), line.y - 20, &total, theme().dim, Font::Small);
        ui.canvas.round(line, 2, theme().line);
        let done = (line.w as u64 * at.min(self.length()) / self.length()) as i32;
        ui.canvas.round(Rect::new(line.x, line.y, done.max(4), 5), 2, theme().accent);

        // The tones that sound right now.
        let show = Rect::new(left.x, cover.bottom() + 14, left.w, line.y - 28 - cover.bottom() - 14);
        if show.h > 30 {
            ui.canvas.round(show, 10, theme().card);
            let inner = show.inset(14);
            let each = inner.w / BANDS as i32;
            let start = inner.x + (inner.w - each * BANDS as i32) / 2;
            for (i, &v) in self.bars.iter().enumerate() {
                let h = (inner.h * v.min(100) / 100).max(4);
                let color = mix(song.colors.0, song.colors.1, (i * 256 / BANDS) as u32);
                ui.canvas.round(Rect::new(start + i as i32 * each + 2, inner.bottom() - h, each - 4, h), 3, color);
            }
        }

        // All songs.
        ui.canvas.round(list, 10, theme().card);
        ui.canvas.text(list.x + 14, list.y + 14, "Playlist", theme().text, Font::Bold);
        let count = format!("{} songs", SONGS.len());
        ui.canvas.text(list.right() - 14 - Font::Small.width(&count), list.y + 15, &count, theme().dim, Font::Small);
        for (i, s) in SONGS.iter().enumerate() {
            let row = Rect::new(list.x + 6, list.y + 42 + 52 * i as i32, list.w - 12, 48);
            if row.bottom() > list.bottom() {
                break;
            }
            if i == playing || ui.hovers(Action::Song(i)) {
                ui.canvas.round(row, 8, theme().button);
            }
            if i == playing {
                ui.canvas.round(Rect::new(row.x, row.y + 10, 3, 28), 1, theme().accent);
            }
            let cover = Rect::new(row.x + 10, row.y + 8, 32, 32);
            draw_cover(ui, cover, 7, s.colors);
            note_sign(ui, cover.x + 16, cover.y + 16, 3, paint::WHITE);
            let room = row.right() - cover.right() - 18;
            ui.canvas.text(cover.right() + 10, row.y + 7, &Font::Regular.fit(s.title, room), theme().text, Font::Regular);
            ui.canvas.text(cover.right() + 10, row.y + 27, &Font::Small.fit(s.composer, room), theme().dim, Font::Small);
            ui.hit(row, Action::Song(i));
        }
    }
}

/// A square that changes color from top to bottom.
fn draw_cover(ui: &mut Ui, r: Rect, radius: i32, (top, bottom): (u32, u32)) {
    let old = ui.canvas.clip;
    for y in r.y..r.bottom() {
        ui.canvas.clip = old.intersect(Rect::new(r.x, y, r.w, 1));
        if ui.canvas.clip.h > 0 {
            ui.canvas.round(r, radius, mix(top, bottom, ((y - r.y) * 256 / r.h) as u32));
        }
    }
    ui.canvas.clip = old;
}

/// Two notes with a beam, around (x, y). `s` is about a tenth of the height.
fn note_sign(ui: &mut Ui, x: i32, y: i32, s: i32, color: u32) {
    let at = |dx: i32, dy: i32| (x * 16 + dx * s * 2, y * 16 + dy * s * 2);
    for side in [-1, 1] {
        let lift = -side * 3;
        ui.canvas.line(at(side * 14 - 5, 17 + lift), at(side * 14 - 2, 16 + lift), 20 * s, color);
        ui.canvas.line(at(side * 14 + 2, 14 + lift), at(side * 14 + 2, -16 + lift), 5 * s, color);
    }
    ui.canvas.line(at(-12, -12), at(16, -18), 9 * s, color);
}

/// A triangle of height `2 * s`, pointing right (1) or left (-1).
fn triangle(ui: &mut Ui, x: i32, y: i32, s: i32, side: i32) {
    for dy in -s..=s {
        let long = (s - dy.abs()) * 2 * 14 / 16 * 16;
        let from = (x - side * (s * 3 / 4)) * 16;
        ui.canvas.line((from, (y + dy) * 16), (from + side * long, (y + dy) * 16), 16, paint::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_are_well_formed() {
        let mut m = Music::new();
        for i in 0..SONGS.len() {
            m.choose(i);
            let end = |p: usize| m.notes[p].last().unwrap().1;
            assert_eq!(end(0), end(1), "{}", SONGS[i].title);
            assert!(m.notes.iter().flatten().all(|n| n.2 == 0 || (36..90).contains(&n.2)), "{}", SONGS[i].title);
        }
        assert_eq!(frequency(69) / 1000, 440);
        assert_eq!(frequency(60) / 1000, 261);
    }

    /// How strongly the sound contains a frequency.
    fn strength(samples: &[i16], hz: f64, rate: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &s) in samples.iter().enumerate() {
            let a = i as f64 * hz / rate * std::f64::consts::TAU;
            re += s as f64 * a.cos();
            im += s as f64 * a.sin();
        }
        (re * re + im * im).sqrt() / samples.len() as f64
    }

    #[test]
    fn the_right_notes_sound() {
        let mut m = Music::new();
        m.volume = 100;
        let mut out = vec![0; m.length() as usize];
        m.fill(&mut out);
        let step = m.samples_per_step() as usize;
        // The melody starts with E, E, F, G, G, F, E, D.
        for (i, want) in [329.6, 329.6, 349.2, 392.0, 392.0, 349.2, 329.6, 293.7].into_iter().enumerate() {
            let part = &out[i * 2 * step + 500..(i + 1) * 2 * step - 500];
            let best = [261.6, 293.7, 329.6, 349.2, 392.0, 440.0, 493.9]
                .into_iter()
                .max_by(|a, b| strength(part, *a, 22050.0).total_cmp(&strength(part, *b, 22050.0)));
            assert_eq!(best, Some(want), "note {i}");
        }
        let loudest = out.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((8000..32000).contains(&loudest), "{loudest}");
        assert!(out[out.len() - 4000..].iter().all(|s| s.abs() < 100), "does not fade out");
        // No clicks: neighbouring samples are close to each other.
        let jump = out.windows(2).map(|w| (w[1] as i32 - w[0] as i32).abs()).max().unwrap();
        assert!(jump < 6000, "{jump}");
    }

    #[test]
    fn the_next_song_follows() {
        let mut m = Music::new();
        let mut out = vec![0; 4096];
        for _ in 0..m.length() / 4096 + 2 {
            m.fill(&mut out);
        }
        assert_eq!(m.song, 1);
    }
}
