//! Chatting with a language model. The model is an AI job that waits for
//! questions. The conversation text is kept here, outside the job's memory, so
//! that it outlives the job.

use crate::cpu::{self, Global};
use crate::sched::{self, Text};
use crate::{jobs, log, storage};
use ai::admit::Priority;
use alloc::string::String;
use core::fmt::Write;
use llm::{End, Settings, Step};
use ui::{Chat, ChatState};

/// Longest conversation, in tokens.
const CONTEXT: usize = 2048;
pub const FOLDER: &str = "/models";
const QUESTION: usize = 1000;

struct Shared {
    /// What the desktop shows.
    view: Chat,
    path: Text,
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
}

static CHAT: Global<Shared> = Global::new(Shared {
    view: Chat::EMPTY,
    path: Text::EMPTY,
    question: [0; QUESTION],
    question_len: 0,
    echo: false,
    stop: false,
    forget: false,
    last: (0, 0, 0),
});

/// Load a model. Returns the job's number and its memory budget.
pub fn start(path: &str) -> Result<(u32, usize), &'static str> {
    let short = Text::new(format_args!("{path}"));
    if short.as_str() != path {
        return Err("the file name is too long or has special characters");
    }
    let loaded = "a model is already loaded, stop it first";
    if active() {
        return Err(loaded);
    }
    let mem = llm::memory_needed(&mut storage::File::open(path)?, CONTEXT)?;
    // Nothing may come between the check and the new job.
    let id = cpu::without_irqs(|| {
        if active() {
            return Err(loaded);
        }
        let id = sched::submit(jobs::Kind::Chat, Priority::High, mem)?;
        CHAT.with(|c| {
            (c.path, c.question_len, c.stop, c.forget) = (short, 0, false, false);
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

fn active() -> bool {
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

/// The job itself.
pub fn run(id: u32) -> Text {
    let path = CHAT.with(|c| c.path);
    let set = |state| CHAT.with(|c| c.view.state = state);
    set(ChatState::Loading(0));
    let start = cpu::tsc();
    let loaded = storage::File::open(path.as_str()).and_then(|mut file| {
        let progress = |percent| set(ChatState::Loading(percent as u8));
        let chat = llm::Chat::load(&mut file, CONTEXT, Settings::new(cpu::tsc()), progress)?;
        file.finish()?;
        Ok(chat)
    });
    let mut chat = match loaded {
        Ok(c) => c,
        Err(e) => return Text::new(format_args!("could not load {}: {e}", path.as_str())),
    };
    chat.set_clock(|| cpu::micros_since(0));
    let mut ms = Some(cpu::micros_since(start) / 1000);

    let mut question = [0; QUESTION];
    loop {
        CHAT.with(|c| {
            let (used, limit) = chat.usage();
            (c.view.tokens, c.view.limit) = (used as u32, limit as u32);
            if c.question_len == 0 && !c.forget {
                c.view.state = ChatState::Ready;
            }
        });
        // Only now, so that a question asked as soon as this appears is taken.
        if let Some(ms) = ms.take() {
            log!("[job {id}] {} is ready after {}.{} s", path.as_str(), ms / 1000, ms % 1000 / 100);
        }
        sched::block_unless(|| CHAT.with(|c| c.question_len > 0 || c.forget));
        let (forget, len, echo) = CHAT.with(|c| {
            if c.forget {
                // This also drops a question that came before.
                (c.forget, c.question_len) = (false, 0);
                c.view.clear();
                return (true, 0, false);
            }
            question = c.question;
            (false, core::mem::take(&mut c.question_len), c.echo)
        });
        if forget {
            chat.reset();
        } else if let Ok(text) = core::str::from_utf8(&question[..len]) {
            if len > 0 {
                answer(&mut chat, text, echo);
            }
        }
    }
}

fn answer(chat: &mut llm::Chat, question: &str, echo: bool) {
    let (asked, mut first, mut wait, mut count) = (cpu::tsc(), 0, 0, 0u64);
    let mut lines = Lines(Text::EMPTY);
    // Tokens per second, times 10. The first one belongs to the question.
    let speed = |first: u64, count: u64| (count - 1) * 10_000_000 / cpu::micros_since(first).max(1);
    let end = chat.ask(question, |step| {
        match step {
            Step::Reading(done, total) => {
                CHAT.with(|c| c.view.state = ChatState::Reading((done * 100 / total) as u8));
            }
            Step::Text(bytes) => {
                if count == 0 {
                    first = cpu::tsc();
                    wait = cpu::micros_since(asked) / 1000;
                }
                count += 1;
                let speed = speed(first, count) as u32;
                CHAT.with(|c| {
                    (c.view.state, c.view.speed) = (ChatState::Writing, speed);
                    c.view.push(bytes);
                });
                if echo {
                    lines.add(bytes);
                }
            }
        }
        !CHAT.with(|c| core::mem::take(&mut c.stop))
    });
    lines.flush();
    CHAT.with(|c| c.last = (count, if count > 1 { speed(first, count) } else { 0 }, wait));
    let note = match end {
        End::Finished => None,
        End::Stopped => Some("Stopped."),
        End::Full => Some("This conversation is full. Start a new one to go on."),
    };
    if let Some(note) = note {
        CHAT.with(|c| {
            c.view.begin(Chat::NOTE);
            c.view.push(note.as_bytes());
        });
        if echo {
            log!("[chat] ({note})");
        }
    }
    if echo {
        let speed = if count > 1 { speed(first, count) } else { 0 };
        log!("[chat] {count} tokens, {}.{} per second", speed / 10, speed % 10);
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
