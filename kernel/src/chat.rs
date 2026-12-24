//! Chatting with a language model. The model is an AI job that waits for
//! questions. The conversation text is kept here, outside the job's memory, so
//! that it outlives the job.

use crate::cpu::{self, Global};
use crate::sched::{self, Text};
use crate::{jobs, log, storage};
use ai::admit::Priority;
use alloc::string::String;
use core::fmt::Write;
use ui::{Chat, ChatState};

/// Longest conversation, in tokens.
const CONTEXT: usize = 2048;
pub const FOLDER: &str = "/models";
const QUESTION: usize = 1000;
/// Most agents answered at once by `agents`.
pub const AGENTS: usize = 8;

struct Shared {
    /// What the desktop shows.
    view: Chat,
    path: Text,
    /// Sampling seed, or 0 for one from the clock.
    seed: u64,
    question: [u8; QUESTION],
    /// 0 when there is no question.
    question_len: usize,
    /// Also write the answer to the system messages.
    echo: bool,
    stop: bool,
    forget: bool,
    /// Tokens of the last answer, tokens per second times 10, and milliseconds
    /// until its first token.
    last: (u64, u64, u64),
    /// Agents asked for by `agents`, 0 for none.
    agents: usize,
    /// How the last `agents` went, once it is over.
    agents_done: Option<Text>,
}

/// Held while a model is started.
static STARTING: Global<()> = Global::new(());
static CHAT: Global<Shared> = Global::new(Shared {
    view: Chat::EMPTY,
    path: Text::EMPTY,
    seed: 0,
    question: [0; QUESTION],
    question_len: 0,
    echo: false,
    stop: false,
    forget: false,
    last: (0, 0, 0),
    agents: 0,
    agents_done: None,
});

/// Load a model. Returns the job's number and its memory budget.
/// `seed` makes answers repeatable, as for comparing systems; `None` varies them.
pub fn start(path: &str, seed: Option<u64>) -> Result<(u32, usize), &'static str> {
    let short = Text::new(format_args!("{path}"));
    if short.as_str() != path {
        return Err("the file name is too long or has special characters");
    }
    let loaded = "a model is already loaded, stop it first";
    if active() {
        return Err(loaded);
    }
    // Room for every agent's conversation: memory grows with the context alone.
    let mem = llm::memory_needed(&mut storage::File::open(path)?, CONTEXT * AGENTS)?;
    // The program that holds it: its code, stacks and the margin its heap leaves.
    let mem = mem + mem / 15 + (8 << 20);
    // Nothing may come between the check and the new job.
    let id = STARTING.with(|()| {
        if active() {
            return Err(loaded);
        }
        let id = sched::submit(jobs::Kind::Chat, Priority::High, mem)?;
        CHAT.with(|c| {
            (c.path, c.seed, c.question_len, c.stop, c.forget) = (short, seed.unwrap_or(0), 0, false, false);
            (c.view.job, c.view.state) = (id, ChatState::Waiting);
            (c.view.tokens, c.view.limit, c.view.speed) = (0, 0, 0);
            c.view.clear();
            let name = path.rsplit('/').next().unwrap_or(path);
            c.view.set_model(name);
        });
        Ok(id)
    })?;
    Ok((id, mem))
}

/// The model that waits for questions, or nothing.
pub fn ready_model() -> String {
    if !active() {
        return String::new();
    }
    CHAT.with(|c| match c.view.state {
        ChatState::Ready | ChatState::Reading(_) | ChatState::Writing => Text::new(format_args!("{}", c.view.model())),
        _ => Text::EMPTY,
    })
    .as_str()
    .into()
}

pub fn active() -> bool {
    let job = CHAT.with(|c| c.view.job);
    job != 0 && sched::is_active(job)
}

/// Copy the conversation for the desktop. Returns why the model ended, if it did.
pub fn view(into: &mut Chat) -> String {
    CHAT.with(|c| into.clone_from(&c.view));
    if into.job == 0 || sched::is_active(into.job) {
        return String::new();
    }
    into.state = ChatState::Off;
    sched::result(into.job).as_str().into()
}

/// Send a message to the model.
pub fn ask(text: &str, echo: bool) -> Result<(), &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("there is no question");
    }
    if text.len() > QUESTION {
        return Err("the question is too long");
    }
    if !active() {
        return Err("no model is loaded, see 'chat'");
    }
    let job = CHAT.with(|c| {
        if c.view.state != ChatState::Ready || c.question_len > 0 {
            return Err("the model is busy");
        }
        c.question[..text.len()].copy_from_slice(text.as_bytes());
        (c.question_len, c.echo, c.stop) = (text.len(), echo, false);
        c.view.state = ChatState::Reading(0);
        c.view.begin(Chat::QUESTION);
        c.view.push(text.as_bytes());
        c.view.begin(Chat::ANSWER);
        Ok(c.view.job)
    })?;
    sched::wake_job(job);
    Ok(())
}

/// Answer `n` questions at once, each in a conversation of its own, as `n` agents
/// would ask. How it went comes from `agents_done`.
pub fn agents(n: usize) -> Result<(), &'static str> {
    if !(1..=AGENTS).contains(&n) {
        return Err("give between 1 and 8 agents");
    }
    if !active() {
        return Err("no model is loaded, see 'chat'");
    }
    let job = CHAT.with(|c| {
        if c.view.state != ChatState::Ready || c.question_len > 0 || c.agents > 0 {
            return Err("the model is busy");
        }
        (c.agents, c.agents_done, c.stop) = (n, None, false);
        c.view.state = ChatState::Writing;
        Ok(c.view.job)
    })?;
    sched::wake_job(job);
    Ok(())
}

/// How the last `agents` went, once it is over; None while it runs.
pub fn agents_done() -> Option<Text> {
    let job = CHAT.with(|c| c.view.job);
    if job == 0 || !sched::is_active(job) {
        return Some(Text::new(format_args!("the model stopped")));
    }
    CHAT.with(|c| c.agents_done.take())
}

/// The answer to the last question from byte `at` on, as much as fits in `buf`.
/// Returns how much that was, and whether the model is still busy with it.
pub fn answer_from(at: usize, buf: &mut [u8]) -> (usize, bool) {
    let job = CHAT.with(|c| c.view.job);
    let alive = job != 0 && sched::is_active(job);
    CHAT.with(|c| {
        let busy = alive && matches!(c.view.state, ChatState::Reading(_) | ChatState::Writing);
        let Some((Chat::ANSWER, text)) = c.view.parts().last() else { return (0, busy) };
        let rest = text.get(at..).unwrap_or(&[]);
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        (n, busy || n < rest.len())
    })
}

/// Tokens of the last answer, tokens per second times 10, and milliseconds until
/// its first token.
pub fn last_speed() -> (u64, u64, u64) {
    CHAT.with(|c| c.last)
}

/// End the current answer early.
pub fn stop() {
    CHAT.with(|c| c.stop = true);
}

/// Start a new conversation.
pub fn forget() {
    let job = CHAT.with(|c| {
        (c.stop, c.forget) = (true, true);
        c.view.job
    });
    sched::wake_job(job);
}

/// The job itself: the `chat` program, in user mode. It holds the model in its
/// own memory and reaches the conversation here through `call`.
pub fn run(id: u32) -> Text {
    let (path, seed) = CHAT.with(|c| (c.path, c.seed));
    let seed = if seed == 0 { cpu::tsc() | 1 } else { seed };
    LOAD.with(|l| *l = Load { file: None, start: cpu::tsc(), logged: false });
    crate::windows::run(id, &alloc::format!("chat {} {} {seed}", path.as_str(), CONTEXT * AGENTS), crate::windows::CHAT)
}

/// The model file while the program reads it, and when loading began.
struct Load {
    file: Option<storage::File>,
    start: u64,
    logged: bool,
}

static LOAD: Global<Load> = Global::new(Load { file: None, start: 0, logged: false });
static ECHO: Global<Lines> = Global::new(Lines(Text::EMPTY));

/// What the chat program asks for, `op` being one of these; see `programs/src/chat.rs`.
pub mod op {
    /// open() -> the model file's size.
    pub const OPEN: u64 = 0;
    /// read(buffer, len): the next bytes of the model.
    pub const READ: u64 = 1;
    /// next(question, used | limit << 32) -> what to do: QUESTION | len << 8,
    /// FORGET, or AGENTS | n << 8. Waits until there is something.
    pub const NEXT: u64 = 2;
    /// reading(percent): reading the question.
    pub const READING: u64 = 3;
    /// text(bytes, len, speed): more of the answer, at speed tokens/s times 10.
    pub const TEXT: u64 = 4;
    /// stop(take) -> 1 if the answer should end.
    pub const STOP: u64 = 5;
    /// answered(count | wait << 32, speed, end): the answer is over.
    pub const ANSWERED: u64 = 6;
    /// agents_done(text, len).
    pub const AGENTS_DONE: u64 = 7;
    pub const QUESTION: u64 = 1;
    pub const FORGET: u64 = 2;
    pub const AGENTS: u64 = 3;
}

/// Why a call from the chat program could not be served. `Load` ends the job
/// as done with that result, as when the kernel loaded models itself.
pub enum Refused {
    Load(Text),
    Bad(&'static str),
}

/// A call from the chat program, job `id`, with its arguments. `slow` runs work
/// that may wait. `memory` checks that a range is the program's own.
pub fn call(id: u32, op: u64, a: u64, b: u64, c: u64, memory: &dyn Fn(u64, u64) -> bool, slow: &dyn Fn(&mut dyn FnMut())) -> Result<u64, Refused> {
    if CHAT.with(|s| s.view.job) != id {
        return Err(Refused::Bad("is not the chat job"));
    }
    let path = CHAT.with(|s| s.path);
    let failed = |e: &str| Refused::Load(Text::new(format_args!("could not load {}: {e}", path.as_str())));
    let bytes = |at: u64, len: u64| -> Result<&'static mut [u8], Refused> {
        if !memory(at, len) {
            return Err(Refused::Bad("passed the chat an address outside its memory"));
        }
        // SAFETY: the range is the program's own, and stays while it runs.
        Ok(unsafe { core::slice::from_raw_parts_mut(at as *mut u8, len as usize) })
    };
    let set = |state| CHAT.with(|s| s.view.state = state);
    match op {
        op::OPEN => {
            set(ChatState::Loading(0));
            let mut opened = Err("");
            slow(&mut || opened = storage::File::open(path.as_str()));
            let file = opened.map_err(failed)?;
            let size = llm::Source::size(&file);
            LOAD.with(|l| l.file = Some(file));
            Ok(size)
        }
        op::READ => {
            let buf = bytes(a, b)?;
            let mut file = LOAD.with(|l| l.file.take()).ok_or(Refused::Bad("read a model it did not open"))?;
            let mut read = Ok(());
            slow(&mut || read = llm::Source::read(&mut file, buf));
            read.map_err(failed)?;
            let (at, size) = (file.position(), llm::Source::size(&file));
            set(ChatState::Loading((at * 100 / size.max(1)) as u8));
            // Once all is read, the checksum and any pin have been checked.
            LOAD.with(|l| l.file = (at < size).then_some(file));
            Ok(0)
        }
        op::NEXT => {
            let question = bytes(a, QUESTION as u64)?;
            CHAT.with(|s| {
                (s.view.tokens, s.view.limit) = (b as u32, (b >> 32) as u32);
                if s.question_len == 0 && !s.forget && s.agents == 0 {
                    s.view.state = ChatState::Ready;
                }
            });
            // Only now, so that a question asked as soon as this appears is taken.
            let first = LOAD.with(|l| (!core::mem::replace(&mut l.logged, true)).then(|| cpu::micros_since(l.start) / 1000));
            if let Some(ms) = first {
                log!("[job {id}] {} is ready after {}.{:02} s", path.as_str(), ms / 1000, ms % 1000 / 10);
            }
            slow(&mut || sched::block_unless(|| CHAT.with(|s| s.question_len > 0 || s.forget || s.agents > 0)));
            Ok(CHAT.with(|s| {
                if s.agents > 0 {
                    return op::AGENTS | (s.agents as u64) << 8;
                }
                if s.forget {
                    // This also drops a question that came before.
                    (s.forget, s.question_len) = (false, 0);
                    s.view.clear();
                    return op::FORGET;
                }
                let len = core::mem::take(&mut s.question_len);
                question[..len].copy_from_slice(&s.question[..len]);
                op::QUESTION | (len as u64) << 8
            }))
        }
        op::READING => {
            set(ChatState::Reading(a.min(100) as u8));
            Ok(0)
        }
        op::TEXT => {
            let text = bytes(a, b)?;
            let echo = CHAT.with(|s| {
                (s.view.state, s.view.speed) = (ChatState::Writing, c as u32);
                s.view.push(text);
                s.echo
            });
            if echo {
                ECHO.with(|e| e.add(text));
            }
            Ok(0)
        }
        op::STOP => Ok(CHAT.with(|s| if a != 0 { core::mem::take(&mut s.stop) } else { s.stop }) as u64),
        op::ANSWERED => {
            let (count, wait, speed) = (a & 0xFFFF_FFFF, a >> 32, b);
            let echo = CHAT.with(|s| {
                s.last = (count, speed, wait);
                s.echo
            });
            if echo {
                ECHO.with(|e| e.flush());
            }
            let note = match c {
                0 => None,
                1 => Some("Stopped."),
                _ => Some("This conversation is full. Start a new one to go on."),
            };
            if let Some(note) = note {
                CHAT.with(|s| {
                    s.view.begin(Chat::NOTE);
                    s.view.push(note.as_bytes());
                });
                if echo {
                    log!("[chat] ({note})");
                }
            }
            if echo {
                log!("[chat] {count} tokens, {}.{} per second", speed / 10, speed % 10);
            }
            Ok(0)
        }
        op::AGENTS_DONE => {
            let text = core::str::from_utf8(bytes(a, b.min(96))?).unwrap_or("(not text)");
            let text = Text::new(format_args!("{text}"));
            log!("[agents] {}", text.as_str());
            CHAT.with(|s| (s.agents, s.agents_done) = (0, Some(text)));
            Ok(0)
        }
        _ => Err(Refused::Bad("made an unknown chat call")),
    }
}

/// Splits an answer into system messages.
struct Lines(Text);

impl Lines {
    fn add(&mut self, bytes: &[u8]) {
        for &b in bytes.iter().filter(|b| b.is_ascii()) {
            let len = self.0.as_str().len();
            if b == b'\n' || len >= 72 && b == b' ' || len >= 85 {
                self.flush();
            }
            if b != b'\n' {
                let _ = self.0.write_char(b as char);
            }
        }
    }
    fn flush(&mut self) {
        if !self.0.as_str().trim().is_empty() {
            log!("[chat] {}", self.0.as_str());
        }
        self.0 = Text::EMPTY;
    }
}

/// The first model on the disk.
pub fn first_model() -> Result<String, &'static str> {
    let none = "there is no .gguf file in /models";
    let list = storage::list(FOLDER).map_err(|_| none)?;
    let file = list.into_iter().find(|e| !e.dir && e.name.ends_with(".gguf")).ok_or(none)?;
    Ok(alloc::format!("{FOLDER}/{}", file.name))
}
