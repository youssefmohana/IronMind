//! Built-in AI jobs. They run in their own task, inside their memory budget.

use crate::cpu::Global;
use crate::{apps, chat, sched::Text};
use ui::{Score, Scores, Training};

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
    use crate::windows;
    // In user mode: a program can only harm itself.
    match kind {
        Kind::Train => windows::run(id, "train", windows::TRAIN),
        Kind::Infer => windows::run(id, "infer", windows::INFER),
        Kind::Bench(n) => windows::run(id, &alloc::format!("bench {n}"), windows::BENCH),
        Kind::Hog => windows::run(id, "hog", windows::HOG),
        Kind::Chat => chat::run(id),
        Kind::App => apps::run(id),
        Kind::Spin => windows::run(id, "spin", windows::SPIN),
    }
}

/// The latest benchmark run, for the desktop.
pub static SCORES: Global<Scores> = Global::new(Scores::EMPTY);

/// The latest training run, for the desktop.
pub static TRAINING: Global<Training> = Global::new(Training::EMPTY);

/// A score from job `id`. The newest run takes the view over.
pub fn show_score(id: u32, score: Score) {
    SCORES.with(|s| {
        if s.job < id {
            *s = Scores { job: id, ..Scores::EMPTY };
        }
        if s.job == id {
            s.push(score);
        }
    });
}

/// Training progress from job `id`, as the program drew it.
pub fn show_training(id: u32, mut view: Training) {
    view.job = id;
    view.loss_len = view.loss_len.min(view.loss.len());
    TRAINING.with(|t| {
        if t.job <= id {
            *t = view;
        }
    });
}
