//! The agents that share the loaded model. Each has a question, an answer that grows,
//! and a share: how many passes of the model it gets when there are more agents than
//! one pass moves on. The chat program does the work and asks here who is in.

use crate::cpu::{self, Global};
use crate::sched;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;
use ui::{AgentCard, AgentState};

/// Most agents at once.
pub const MOST: usize = 32;
const QUESTION: usize = 3000;
/// What is kept of an answer, from its start.
const ANSWER: usize = 16 << 10;
/// Tokens an agent may write, and one of the benchmark's agents.
const LONGEST: u32 = 1024;
const MEASURED: u32 = 300;
/// What `agents <n>` asks, in turn. The benchmark asks Linux the same.
const QUESTIONS: [&str; 3] = [
    "What is the capital of France?",
    "Write a Python function that reverses a string.",
    "Explain what a hash table is in two sentences.",
];

struct Agent {
    card: AgentCard,
    limit: u32,
    stop: bool,
    /// The program has its question.
    taken: bool,
    /// Tokens and time when its speed was last worked out.
    mark: (u32, u64),
}

/// By number. Empty until the first agent, so that a node without a model pays nothing.
static AGENTS: Global<Vec<Agent>> = Global::new(Vec::new());

fn working(a: &Agent) -> bool {
    matches!(a.card.state, AgentState::Waiting | AgentState::Working | AgentState::Paused)
}

/// Add an agent. Returns its number. Call as the kernel, not as a session.
fn add(question: &str, limit: u32) -> Result<usize, &'static str> {
    let question = question.trim();
    if question.is_empty() || question.len() > QUESTION {
        return Err("give the agent a question of up to 3000 letters");
    }
    AGENTS.with(|list| {
        let card = AgentCard { state: AgentState::Waiting, share: 1, question: question.into(), ..AgentCard::default() };
        let agent = Agent { card, limit, stop: false, taken: false, mark: (0, 0) };
        if list.len() < MOST {
            list.push(agent);
            return Ok(list.len() - 1);
        }
        // The number whose agent finished first is used again.
        let i = (0..MOST).filter(|&i| !working(&list[i])).min_by_key(|&i| list[i].mark.1).ok_or("32 agents are at work, that is the most")?;
        list[i] = agent;
        Ok(i)
    })
}

pub fn ask(question: &str) -> Result<usize, &'static str> {
    crate::chat::wants_agents()?;
    let i = sched::kernel_call(|| add(question, LONGEST))?;
    crate::chat::wake();
    Ok(i)
}

/// The answer to `ask` as far as it is there, and whether that is all.
pub fn so_far(i: usize) -> Result<(String, bool), &'static str> {
    let mut text = alloc::vec![0; ANSWER];
    let (state, len) = AGENTS.with(|l| {
        // Its number can go to another agent, but only long after it ended.
        let c = &l.get(i).ok_or("there is no such question")?.card;
        text[..c.answer.len()].copy_from_slice(&c.answer);
        Ok::<_, &'static str>((c.state, c.answer.len()))
    })?;
    let done = match state {
        AgentState::Done => true,
        AgentState::Waiting | AgentState::Working | AgentState::Paused if crate::chat::active() => false,
        AgentState::Waiting | AgentState::Working | AgentState::Paused => return Err("the model is gone"),
        _ => return Err("the answer was stopped"),
    };
    Ok((String::from_utf8_lossy(&text[..len]).into_owned(), done))
}

/// Nobody waits for this answer any more.
pub fn stop(i: usize) {
    AGENTS.with(|l| {
        if let Some(a) = l.get_mut(i) {
            a.stop |= matches!(a.card.state, AgentState::Waiting | AgentState::Working | AgentState::Paused);
        }
    });
    crate::chat::wake();
}

/// Ask, wait and return the answer. It lies in the caller's own memory.
pub fn answer(question: &str, stop: &mut dyn FnMut() -> bool) -> Result<String, &'static str> {
    let i = ask(question)?;
    loop {
        sched::sleep(5);
        if let (text, true) = so_far(i)? {
            return Ok(text);
        }
        if stop() {
            self::stop(i);
            return Err("stopped");
        }
    }
}

/// `n` agents with the benchmark's questions, numbered from 0.
pub fn measure(n: usize) -> Result<(), &'static str> {
    if !(1..=MOST).contains(&n) {
        return Err("give between 1 and 32 agents");
    }
    crate::chat::wants_agents()?;
    if AGENTS.with(|l| l.iter().any(working)) {
        return Err("agents are at work, see: agents");
    }
    sched::kernel_call(|| {
        AGENTS.with(|l| l.clear());
        (0..n).try_for_each(|i| add(QUESTIONS[i % QUESTIONS.len()], MEASURED).map(|_| ()))
    })?;
    crate::chat::wake();
    Ok(())
}

pub fn any_waiting() -> bool {
    AGENTS.with(|l| l.iter().any(|a| a.card.state == AgentState::Waiting))
}

/// The model is gone: so are its agents.
pub fn dropped() {
    AGENTS.with(|l| l.iter_mut().filter(|a| working(a)).for_each(|a| a.card.state = AgentState::Stopped));
}

pub fn stop_all() {
    AGENTS.with(|l| l.iter_mut().filter(|a| working(a)).for_each(end));
}

/// It ends at its next token, which even a paused one gets for that.
fn end(a: &mut Agent) {
    a.stop = true;
    resume(a);
}

fn resume(a: &mut Agent) {
    if a.card.state == AgentState::Paused {
        a.card.state = if a.taken { AgentState::Working } else { AgentState::Waiting };
    }
}

/// What a person or the desktop does with an agent.
pub fn change(i: usize, what: ui::AgentOrder) -> Result<(), &'static str> {
    use ui::AgentOrder::*;
    AGENTS.with(|l| {
        let a = l.get_mut(i).filter(|a| working(a)).ok_or("no agent with this number is at work, see: agents")?;
        match what {
            Share(n @ (1 | 2 | 4)) => a.card.share = n,
            Share(_) => return Err("a share is 1, 2 or 4"),
            // One that has not begun can wait too.
            Pause if a.card.state != AgentState::Paused => a.card.state = AgentState::Paused,
            Pause => return Err("it is paused already"),
            Resume if a.card.state == AgentState::Paused => resume(a),
            Resume => return Err("it is not paused"),
            Stop => end(a),
        }
        Ok(())
    })?;
    crate::chat::wake();
    Ok(())
}

/// Copy what the desktop shows, with at most `tail` bytes of each answer.
pub fn cards(into: &mut Vec<AgentCard>, tail: usize) {
    if !crate::chat::active() {
        dropped();
    }
    AGENTS.with(|l| {
        into.clear();
        into.extend(l.iter().map(|a| {
            let c = &a.card;
            let from = (c.answer.len().saturating_sub(tail)..).find(|&i| c.answer.get(i).is_none_or(|b| b & 0xC0 != 0x80)).unwrap_or(0);
            AgentCard { question: c.question.clone(), answer: c.answer[from..].into(), ..*c }
        }));
    });
}

/// `agents` and `agent <what> ...` in the shell.
pub fn command(args: &[String]) -> Result<String, String> {
    let mut out = String::new();
    let number = |i: usize| args.get(i).and_then(|n| n.parse::<usize>().ok());
    let mut cards = sched::kernel_call(|| {
        let mut cards = Vec::new();
        self::cards(&mut cards, ANSWER);
        cards
    });
    match (args.get(1).map(|s| s.as_str()), number(2)) {
        (None, _) if args[0] == "agents" => {
            if cards.is_empty() {
                return Ok("no agents yet, start one with: agent <question>\n".into());
            }
            let _ = writeln!(out, "{:>3} {:<9} {:>5} {:>7} {:>9}  QUESTION", "NO", "STATE", "SHARE", "TOKENS", "TOKENS/S");
            for (i, c) in cards.iter().enumerate() {
                let _ = writeln!(out, "{i:>3} {:<9} {:>5} {:>7} {:>7}.{}  {:.60}", c.state.name(), c.share, c.tokens, c.speed / 10, c.speed % 10, c.question);
            }
        }
        (Some("show"), Some(i)) if i < cards.len() => {
            let c = cards.swap_remove(i);
            let _ = writeln!(out, "{}\n\n{}\n({}, {} tokens)", c.question, String::from_utf8_lossy(&c.answer), c.state.name(), c.tokens);
        }
        (Some(what @ ("stop" | "pause" | "resume")), Some(i)) => change(i, match what {
            "stop" => ui::AgentOrder::Stop,
            "pause" => ui::AgentOrder::Pause,
            _ => ui::AgentOrder::Resume,
        })?,
        (Some("share"), Some(i)) => change(i, ui::AgentOrder::Share(number(3).unwrap_or(0) as u32))?,
        (Some(what), _) if args[0] == "agent" && !matches!(what, "show" | "share" | "stop" | "pause" | "resume") => {
            let i = ask(&args[1..].join(" "))?;
            let _ = writeln!(out, "agent {i} is at work, see it with: agent show {i}");
        }
        _ => return Err("usage: agent <question> | show <no> | share <no> <1 | 2 | 4> | pause <no> | resume <no> | stop <no>".into()),
    }
    Ok(out)
}

// ---- What the chat program asks, see `chat::op`.

/// The next agent that waits, into `question`: 1 | number << 8 | length << 16, or 0.
pub fn next(question: &mut [u8]) -> u64 {
    AGENTS.with(|l| {
        let Some((i, a)) = l.iter_mut().enumerate().find(|(_, a)| a.card.state == AgentState::Waiting) else { return 0 };
        (a.card.state, a.taken) = (AgentState::Working, true);
        a.mark = (0, cpu::tsc());
        let text = a.card.question.as_bytes();
        let len = text.len().min(question.len());
        question[..len].copy_from_slice(&text[..len]);
        1 | (i as u64) << 8 | (len as u64) << 16
    })
}

/// Whether the program has to do something: somebody is new or works.
pub fn active() -> bool {
    AGENTS.with(|l| l.iter().any(|a| matches!(a.card.state, AgentState::Waiting | AgentState::Working)))
}

/// Two bits for each agent: 0 while it is paused, else 1, 2 or 3 for 1, 2 or 4 shares.
pub fn shares() -> u64 {
    AGENTS.with(|l| {
        let bits = |a: &Agent| if a.card.state == AgentState::Paused { 0 } else { a.card.share.trailing_zeros() as u64 + 1 };
        l.iter().enumerate().fold(0, |all, (i, a)| all | bits(a) << (2 * i))
    })
}

/// A token of agent `i`. Returns whether it goes on.
pub fn text(i: usize, bytes: &[u8]) -> bool {
    /// Speed is worked out over at least this long.
    const WINDOW: u64 = 1_000_000;
    // The answer stays when the program that writes it has ended, so it must not be in
    // that program's memory, which is another's by then.
    let add = |l: &mut Vec<Agent>| {
        let Some(a) = l.get_mut(i) else { return false };
        a.card.tokens += 1;
        let room = ANSWER - a.card.answer.len();
        a.card.answer.extend_from_slice(&bytes[..bytes.len().min(room)]);
        let us = cpu::micros_since(a.mark.1);
        if us >= WINDOW {
            a.card.speed = ((a.card.tokens - a.mark.0) as u64 * 10_000_000 / us) as u32;
            a.mark = (a.card.tokens, cpu::tsc());
        }
        a.card.tokens < a.limit && !a.stop
    };
    sched::kernel_call(|| AGENTS.with(add))
}

pub fn ended(i: usize, how: u64) {
    AGENTS.with(|l| {
        if let Some(a) = l.get_mut(i) {
            a.card.state = match how {
                0 => AgentState::Done,
                1 if !a.stop => AgentState::Done, // as long as an answer may be
                1 => AgentState::Stopped,
                _ => AgentState::Full,
            };
            a.card.speed = 0;
            a.mark.1 = cpu::tsc();
        }
    });
}
