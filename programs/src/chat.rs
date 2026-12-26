//! The `chat` job: a language model, in user mode. The model lives in this
//! program's memory, inside the job's budget. The conversation, the desktop's
//! view of it and the model file stay with the kernel, which this program asks
//! for the next question and tells about the answer (`kernel/src/chat.rs`).
//!
//! Started by the kernel as `chat <model> <context> <seed>`.
#![no_std]
#![no_main]

extern crate alloc;

use llm::{End, Settings, Step};

rt::main!(main);

/// Longest question, as the kernel keeps it.
const QUESTION: usize = 3000;
/// Most agents at once, as in the kernel.
const MOST: usize = 32;
/// FNV-1a's starting value.
const FNV: u64 = 0xcbf2_9ce4_8422_2325;

/// The kernel's chat calls, see `chat::op` there.
mod op {
    pub const OPEN: u64 = 0;
    pub const READ: u64 = 1;
    pub const NEXT: u64 = 2;
    pub const READING: u64 = 3;
    pub const TEXT: u64 = 4;
    pub const STOP: u64 = 5;
    pub const ANSWERED: u64 = 6;
    pub const AGENTS_DONE: u64 = 7;
    pub const AGENT_NEXT: u64 = 8;
    pub const AGENT_SHARES: u64 = 9;
    pub const AGENT_TEXT: u64 = 10;
    pub const AGENT_ENDED: u64 = 11;
    pub const FORGET: u64 = 2;
    pub const AGENTS: u64 = 3;
}

fn chat(op: u64, a: u64, b: u64, c: u64) -> u64 {
    // SAFETY: callers give addresses of this program's own, with their lengths.
    unsafe { rt::syscall(rt::call::CHAT, op, a, b, c).0 }
}

/// The model file, read through the kernel, which checks it and ends the job
/// if it cannot be read.
struct Model {
    size: u64,
    at: u64,
}

impl llm::Source for Model {
    fn size(&self) -> u64 {
        self.size
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<(), &'static str> {
        chat(op::READ, buf.as_mut_ptr() as u64, buf.len() as u64, 0);
        self.at += buf.len() as u64;
        Ok(())
    }
}

fn main() -> i32 {
    // As the kernel does at boot: AVX2 once the CPU and kernel allow it, SSE otherwise.
    ai::simd::detect();
    ai::parallel::set_runner(rt::parallel::run);
    let mut args = rt::args().split_whitespace().skip(1);
    let path = args.next().unwrap_or("the model");
    let context = args.next().and_then(|w| w.parse().ok()).unwrap_or(2048);
    let seed = args.next().and_then(|w| w.parse().ok()).unwrap_or(1);
    let mut model = Model { size: chat(op::OPEN, 0, 0, 0), at: 0 };
    let mut talk = match llm::Chat::load(&mut model, context, Settings::new(seed), |_| {}) {
        Ok(c) => c,
        Err(e) => rt::finish(&alloc::format!("could not load {path}: {e}")),
    };
    // Read what loading left, so that the kernel checks the whole file.
    let mut rest = alloc::vec![0; 256 << 10];
    while model.at < model.size {
        let n = ((model.size - model.at) as usize).min(rest.len());
        let _ = llm::Source::read(&mut model, &mut rest[..n]);
    }
    drop(rest);
    talk.set_clock(rt::micros);

    let mut question = [0u8; QUESTION];
    loop {
        let (used, limit) = talk.usage();
        let next = chat(op::NEXT, question.as_mut_ptr() as u64, used as u64 | (limit as u64) << 32, 0);
        match next & 0xFF {
            op::AGENTS => agents(&mut talk),
            op::FORGET => talk.reset(),
            _ => {
                let len = ((next >> 8) as usize).min(QUESTION);
                if let Ok(text) = core::str::from_utf8(&question[..len]) {
                    if len > 0 {
                        answer(&mut talk, text);
                    }
                }
            }
        }
    }
}

/// Tokens per second, times 10. The first token belongs to the question.
fn speed(first: u64, count: u64) -> u64 {
    (count - 1) * 10_000_000 / (rt::micros() - first).max(1)
}

fn answer(talk: &mut llm::Chat, question: &str) {
    let (asked, mut first, mut wait, mut count) = (rt::micros(), 0, 0, 0u64);
    let end = talk.ask(question, |step| {
        match step {
            Step::Reading(done, total) => {
                chat(op::READING, (done * 100 / total.max(1)) as u64, 0, 0);
            }
            Step::Text(bytes) => {
                if count == 0 {
                    first = rt::micros();
                    wait = (first - asked) / 1000;
                }
                count += 1;
                chat(op::TEXT, bytes.as_ptr() as u64, bytes.len() as u64, speed(first, count));
            }
        }
        chat(op::STOP, 1, 0, 0) == 0
    });
    let rate = if count > 1 { speed(first, count) } else { 0 };
    chat(op::ANSWERED, count | wait << 32, rate, code(end));
}

/// Agents that ask at the same time, as the kernel keeps them.
struct Deck {
    /// Two bits each, see `agents::shares` in the kernel.
    shares: u64,
    /// How many are at work.
    joined: usize,
    seats: [Seat; MOST],
    /// Lines about those that ended, by number, for the end.
    over: alloc::vec::Vec<(usize, alloc::string::String)>,
    tokens: u64,
}

/// What is measured of an agent: when it joined, its first and latest word, the count
/// of its tokens, and a checksum to compare with the same agent elsewhere.
#[derive(Clone, Copy)]
struct Seat {
    joined: u64,
    first: u64,
    last: u64,
    count: u64,
    sum: u64,
}

impl llm::Agents for Deck {
    fn next(&mut self) -> Option<(usize, alloc::string::String)> {
        let mut question = [0u8; QUESTION];
        let next = chat(op::AGENT_NEXT, question.as_mut_ptr() as u64, self.joined as u64, 0);
        if next == 0 {
            self.shares = chat(op::AGENT_SHARES, 0, 0, 0);
            return None;
        }
        let (i, len) = ((next >> 8) as usize & 0xFF, ((next >> 16) as usize).min(QUESTION));
        let i = i.min(MOST - 1);
        self.joined += 1;
        self.seats[i] = Seat { joined: rt::micros(), first: 0, last: 0, count: 0, sum: FNV };
        Some((i, alloc::string::String::from_utf8_lossy(&question[..len]).into_owned()))
    }
    fn share(&mut self, i: usize) -> u32 {
        [0, 1, 2, 4][(self.shares >> (2 * i) & 3) as usize]
    }
    fn text(&mut self, i: usize, bytes: &[u8]) -> bool {
        let s = &mut self.seats[i];
        s.last = rt::micros() - s.joined;
        if s.count == 0 {
            s.first = s.last;
        }
        s.count += 1;
        s.sum = bytes.iter().fold(s.sum, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        self.tokens += 1;
        chat(op::AGENT_TEXT, i as u64, bytes.as_ptr() as u64, bytes.len() as u64) != 0
    }
    fn ended(&mut self, i: usize, end: End) {
        self.joined -= 1;
        let s = &self.seats[i];
        let line = alloc::format!(
            "[agent {i}] {end:?}, first word after {} ms, done after {} ms, {} tokens, answer {:016x}",
            s.first / 1000,
            s.last / 1000,
            s.count,
            s.sum
        );
        self.over.push((i, line));
        chat(op::AGENT_ENDED, i as u64, code(end), 0);
        if self.over.len() == MOST {
            self.report();
        }
    }
}

impl Deck {
    fn report(&mut self) {
        self.over.sort_by_key(|l| l.0);
        for (_, line) in self.over.drain(..) {
            rt::println!("{line}");
        }
    }
}

fn code(end: End) -> u64 {
    match end {
        End::Finished => 0,
        End::Stopped => 1,
        End::Full => 2,
    }
}

/// Answers all agents, those that join meanwhile too, until none is left.
fn agents(talk: &mut llm::Chat) {
    let empty = Seat { joined: 0, first: 0, last: 0, count: 0, sum: FNV };
    let mut deck = Deck { shares: 0, joined: 0, seats: [empty; MOST], over: alloc::vec::Vec::new(), tokens: 0 };
    let start = rt::micros();
    // The seed the benchmark gives Linux, so the answers can be compared.
    talk.serve(1, &mut deck);
    let total = (rt::micros() - start).max(1);
    let n = deck.over.len();
    deck.report();
    let rate = deck.tokens * 10_000_000 / total;
    let text = alloc::format!("{n} agents: {} tokens in {} ms, {}.{} tokens/s in all", deck.tokens, total / 1000, rate / 10, rate % 10);
    chat(op::AGENTS_DONE, text.as_ptr() as u64, text.len() as u64, 0);
}
