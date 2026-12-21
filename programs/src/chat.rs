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
const QUESTION: usize = 1000;
/// What `agents` asks, in turn. The benchmark asks Linux the same.
const AGENT_QUESTIONS: [&str; 3] = [
    "What is the capital of France?",
    "Write a Python function that reverses a string.",
    "Explain what a hash table is in two sentences.",
];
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
    pub const FORGET: u64 = 2;
    pub const AGENTS: u64 = 3;
}

fn chat(op: u64, a: u64, b: u64, c: u64) -> u64 {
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
            op::AGENTS => agents(&mut talk, (next >> 8) as usize),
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
    let end = match end {
        End::Finished => 0,
        End::Stopped => 1,
        End::Full => 2,
    };
    chat(op::ANSWERED, count | wait << 32, rate, end);
}

/// Answers `n` of `AGENT_QUESTIONS` at once and logs, per agent, when its first
/// word came, when it finished and a checksum of its answer, to compare with the
/// same agents elsewhere.
fn agents(talk: &mut llm::Chat, n: usize) {
    const MOST: usize = 8;
    let n = n.min(MOST);
    let questions: alloc::vec::Vec<&str> = (0..n).map(|i| AGENT_QUESTIONS[i % AGENT_QUESTIONS.len()]).collect();
    let start = rt::micros();
    let (mut first, mut done, mut count, mut sum) = ([0u64; MOST], [0u64; MOST], [0u64; MOST], [FNV; MOST]);
    // The seed the benchmark gives Linux, so the answers can be compared.
    let ends = talk.ask_all(&questions, 1, |i, bytes| {
        let now = rt::micros() - start;
        if count[i] == 0 {
            first[i] = now;
        }
        (done[i], count[i]) = (now, count[i] + 1);
        sum[i] = bytes.iter().fold(sum[i], |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        count[i] < 300 && chat(op::STOP, 0, 0, 0) == 0
    });
    let total = (rt::micros() - start).max(1);
    for i in 0..n {
        rt::println!(
            "[agent {i}] {:?}, first word after {} ms, done after {} ms, {} tokens, answer {:016x}",
            ends[i],
            first[i] / 1000,
            done[i] / 1000,
            count[i],
            sum[i]
        );
    }
    let tokens: u64 = count.iter().sum();
    let rate = tokens * 10_000_000 / total;
    let text = alloc::format!("{n} agents: {tokens} tokens in {} ms, {}.{} tokens/s in all", total / 1000, rate / 10, rate % 10);
    chat(op::AGENTS_DONE, text.as_ptr() as u64, text.len() as u64, 0);
}
