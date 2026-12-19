//! Built-in AI jobs. They run in their own task, inside their memory budget.

use crate::cpu::{self, Global};
use crate::{apps, chat, log, sched, sched::Text, storage};
use ai::nn::{test_circle, train_circle, Mlp, Progress, CIRCLE_SAMPLES};
use alloc::vec::Vec;
use ui::{Score, Scores, Training, GRID, SAMPLES};

const _: () = assert!(CIRCLE_SAMPLES == SAMPLES);

#[derive(Clone, Copy)]
pub enum Kind {
    Train,
    Infer,
    Bench(usize),
    Hog,
    Spin,
    /// Started by `chat::start`.
    Chat,
    /// Started by `apps::start`.
    App,
}

impl Kind {
    pub fn parse(name: &str, size: Option<usize>) -> Option<Self> {
        match name {
            "train" => Some(Self::Train),
            "infer" => Some(Self::Infer),
            "bench" => Some(Self::Bench(size.unwrap_or(256))),
            "hog" => Some(Self::Hog),
            "spin" => Some(Self::Spin),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Train => "train",
            Self::Infer => "infer",
            Self::Bench(_) => "bench",
            Self::Hog => "hog",
            Self::Spin => "spin",
            Self::Chat => "chat",
            Self::App => "app",
        }
    }
}

pub fn run(id: u32, kind: Kind) -> Text {
    match kind {
        Kind::Train => train(id),
        Kind::Infer => infer(id),
        Kind::Bench(n) => bench(id, n),
        Kind::Hog => hog(id),
        Kind::Chat => chat::run(id),
        Kind::App => apps::run(id),
        Kind::Spin => loop {
            core::hint::spin_loop();
        },
    }
}

/// The latest benchmark run, for the desktop.
pub static SCORES: Global<Scores> = Global::new(Scores::EMPTY);

/// The latest training run, for the desktop.
pub static TRAINING: Global<Training> = Global::new(Training::EMPTY);

const MODEL_DIR: &str = "/models";
const MODEL: &str = "/models/circle.rnn";

fn show(id: u32, p: &Progress) {
    // Work on copies: this allocates, and that must not happen inside a lock.
    let (mut grid, mut points) = ([0; GRID * GRID], [[0; 3]; SAMPLES]);
    p.paint(&mut grid, &mut points);
    TRAINING.with(|t| {
        if t.job != id {
            return; // a newer run took over the view
        }
        t.step = p.step as u32;
        t.correct = p.correct as u32;
        if t.loss_len < t.loss.len() {
            t.loss[t.loss_len] = (p.loss * 1000.0) as u32;
            t.loss_len += 1;
        }
        t.grid = grid;
        t.points = points;
    });
}

fn train(id: u32) -> Text {
    const STEPS: usize = 1000;
    let start = cpu::tsc();
    let mut result = (0.0, 0);
    TRAINING.with(|t| *t = Training { job: id, steps: STEPS as u32, ..Training::EMPTY });
    let net = train_circle(STEPS, |p| {
        if p.step % 250 == 0 && p.step < STEPS {
            log!("[job {id}] step {}: loss {:.3}, {}/{SAMPLES} correct", p.step, p.loss, p.correct);
        }
        show(id, &p);
        result = (p.loss, p.correct);
    });
    let ms = cpu::micros_since(start) / 1000;
    match save(&net) {
        Ok(()) => log!("[job {id}] saved {MODEL}"),
        Err(e) => log!("[job {id}] the network was not saved: {e}"),
    }
    Text::new(format_args!("loss {:.3}, {}/{SAMPLES} correct, {ms} ms", result.0, result.1))
}

fn save(net: &Mlp) -> Result<(), &'static str> {
    if storage::is_dir(MODEL_DIR).is_err() {
        storage::make_dir(MODEL_DIR)?;
    }
    storage::write(MODEL, &net.to_bytes())
}

/// Load the saved network and test it on new points.
fn infer(id: u32) -> Text {
    let bytes = match storage::read(MODEL, 1 << 20) {
        Ok(b) => b,
        Err(e) => return Text::new(format_args!("could not load {MODEL}: {e}")),
    };
    let Some(mut net) = Mlp::from_bytes(&bytes, SAMPLES) else {
        return Text::new(format_args!("{MODEL} is not a network"));
    };
    let mut result = (0.0, 0);
    TRAINING.with(|t| *t = Training { job: id, ..Training::EMPTY });
    let ok = test_circle(&mut net, |p| {
        show(id, &p);
        result = (p.loss, p.correct);
    });
    if !ok {
        return Text::new(format_args!("{MODEL} expects different inputs"));
    }
    Text::new(format_args!("loaded network: loss {:.3}, {}/{SAMPLES} new points correct", result.0, result.1))
}

/// The AI and security benchmark, the same code as on Linux (the `bench` crate).
fn bench(id: u32, n: usize) -> Text {
    let budget = sched::jobs().iter().find(|j| j.id == id).map_or(16 << 20, |j| j.mem);
    SCORES.with(|s| *s = Scores { job: id, ..Scores::EMPTY });
    // Leave room for the job's own lists and the allocator's bookkeeping.
    let scores = bench::run(n, budget.saturating_sub(4 << 20), &|| cpu::micros_since(0), |s| {
        log!("[job {id}] {s}");
        let score = Score { security: s.area == bench::Area::Security, name: s.name, unit: s.unit, milli: s.milli };
        SCORES.with(|v| v.push(score));
    });
    let f = scores[0].milli;
    Text::new(format_args!("{} tests, see the log; {n}x{n} f32 matrix product: {}.{:02} GFLOPS", scores.len(), f / 1000, f % 1000 / 10))
}

/// Allocates until its budget runs out, to show that the limit holds.
fn hog(id: u32) -> Text {
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    loop {
        blocks.push(alloc::vec![1u8; 1 << 20]);
        if blocks.len() % 8 == 0 {
            log!("[job {id}] holding {} MB", blocks.len());
        }
    }
}
