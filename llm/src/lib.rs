//! Runs small language models from GGUF files. no_std, testable on the host.

#![cfg_attr(not(test), no_std)]
extern crate alloc;

mod gguf;
mod model;
mod ops;
mod tokenizer;

pub use gguf::{memory_needed, Source};
pub use ops::{Matrix, Quantized, BLOCK};

use ai::tensor::Rng;
use alloc::string::String;
use alloc::vec::Vec;
use gguf::{read_header, Stream};
use model::{Model, BATCH};
use tokenizer::Tokenizer;

pub type Error = &'static str;

const SYSTEM: &str = "You are a helpful assistant.";
/// Recent tokens that are less likely to be repeated.
const MEMORY: usize = 64;
/// Most tokens guessed ahead per pass.
const DRAFTS: usize = BATCH - 1;

/// A clock in microseconds, from any fixed time.
pub type Clock = fn() -> u64;

/// What drafting costs and gains on this machine, learned while answering. An
/// extra token in a pass costs a tenth of a pass on 8 cores of a laptop, half of
/// one on 1 core, and nearly a whole one in an emulator, so whether drafting pays
/// can only be measured.
#[derive(Clone, Copy, Debug)]
struct Drafting {
    /// Microseconds for a pass over one token, and for each further token. 0 until
    /// measured.
    one: f32,
    more: f32,
    /// Chance that a drafted token is kept, if the ones before it were.
    kept: f32,
}

impl Drafting {
    const START: Drafting = Drafting { one: 0.0, more: 0.0, kept: 0.5 };

    /// How many tokens to draft, at most `max`: the number with the most tokens
    /// expected per microsecond, (1 + p + ... + p^k) / (one + k * more).
    fn best(&self, max: usize) -> usize {
        if self.one == 0.0 || max == 0 {
            return 0; // measure a plain pass first
        }
        if self.more == 0.0 {
            return 1; // then one with a draft
        }
        let (mut best, mut most, mut gain, mut p) = (0, 1.0 / self.one, 1.0, 1.0);
        for k in 1..=max {
            p *= self.kept;
            gain += p;
            let rate = gain / (self.one + k as f32 * self.more);
            if rate > most {
                (best, most) = (k, rate);
            }
        }
        best
    }

    /// A pass over `fed` tokens took `us`.
    fn passed(&mut self, fed: usize, us: u64) {
        let (t, mix) = (us as f32, |old: f32, new: f32| if old == 0.0 { new } else { 0.9 * old + 0.1 * new });
        if fed == 1 {
            self.one = mix(self.one, t.max(1.0));
        } else if self.one > 0.0 {
            self.more = mix(self.more, ((t - self.one) / (fed - 1) as f32).max(1.0));
        }
    }

    /// Of `drafted` tokens, the first `kept` were right. 0 drafted: nothing was
    /// tried, so the chance drifts back towards even and drafting is tried again.
    fn checked(&mut self, drafted: usize, kept: usize) {
        if drafted == 0 {
            self.kept = 0.99 * self.kept + 0.005;
        }
        for i in 0..drafted.min(kept + 1) {
            self.kept = 0.95 * self.kept + if i < kept { 0.05 } else { 0.0 };
        }
    }
}

pub struct Settings {
    /// 0 always picks the most likely token.
    pub temperature: f32,
    pub top_k: usize,
    pub top_p: f32,
    pub repeat_penalty: f32,
    pub seed: u64,
}

impl Settings {
    /// The settings that Qwen recommends for its models.
    pub fn new(seed: u64) -> Self {
        Settings { temperature: 0.7, top_k: 20, top_p: 0.8, repeat_penalty: 1.1, seed }
    }
}

pub enum Step<'a> {
    /// Reading the question: tokens done and in total.
    Reading(usize, usize),
    /// Part of the answer. It can end in the middle of a character.
    Text(&'a [u8]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Finished,
    /// The caller asked to stop.
    Stopped,
    /// No room is left in the model's memory.
    Full,
}

/// One conversation: what the model has read in it and where its memory is.
/// A `Chat` holds one; `Chat::ask_all` answers several at once.
pub struct Talk {
    /// Which of the model's memories it uses.
    slot: usize,
    rng: Rng,
    position: usize,
    /// Every token the model has seen, in order.
    history: Vec<u32>,
    /// Tokens that belong before the next question.
    pending: Vec<u32>,
    recent: Vec<u32>,
}

impl Talk {
    fn new(slot: usize, seed: u64) -> Talk {
        Talk { slot, rng: Rng(seed | 1), position: 0, history: Vec::new(), pending: Vec::new(), recent: Vec::new() }
    }
}

/// Who asks for several agents, hears their answers and shares the model between
/// them, see `Chat::serve`.
pub trait Agents {
    /// The number and question of an agent that wants to join, if there is one. Asked
    /// before every pass until it says None.
    fn next(&mut self) -> Option<(usize, String)>;
    /// An agent's share of the passes: 1, 2 or 4, or 0 while it is paused.
    fn share(&mut self, _id: usize) -> u32 {
        1
    }
    /// Part of an agent's answer. False stops it.
    fn text(&mut self, id: usize, bytes: &[u8]) -> bool;
    fn ended(&mut self, id: usize, end: End);
}

struct Agent {
    id: usize,
    talk: Talk,
    prompt: Vec<u32>,
    /// The token chosen last, not yet shown or fed.
    next: u32,
    /// Grows by `COST` / share for each token.
    used: u64,
    over: bool,
}

/// What a token costs an agent with one share.
const COST: u64 = 4;

/// Who gets the next pass, and what it costs each: those who had the least for their
/// share. Up to `BATCH` agents fit in one, and with more than that every pass is full.
/// With fewer, those that are ahead wait, which costs speed in all.
///
/// Nobody can get more than one token per pass, or any while paused. What an agent could
/// not use is not saved up for later.
fn turn(agents: &mut [Agent], mut share: impl FnMut(usize) -> u32) -> Vec<(usize, u64)> {
    let most = agents.iter().map(|a| a.used).max().unwrap_or(0);
    agents.iter_mut().for_each(|a| a.used = a.used.max(most.saturating_sub(2 * COST)));
    let mut ready: Vec<(usize, u64)> = Vec::with_capacity(agents.len());
    for (i, a) in agents.iter().enumerate() {
        match share(a.id) {
            0 => {}
            n => ready.push((i, (COST / n as u64).max(1))),
        }
    }
    let Some(least) = ready.iter().map(|&(i, _)| agents[i].used).min() else { return ready };
    if ready.len() <= BATCH {
        ready.retain(|&(i, _)| agents[i].used < least + COST);
    }
    ready.sort_by_key(|&(i, _)| agents[i].used);
    ready.truncate(BATCH);
    ready
}

/// Tokens fed one after another from `position` on, in memory `slot`.
fn places(slot: usize, position: usize) -> [(usize, usize); BATCH] {
    core::array::from_fn(|j| (slot, position + j))
}

/// A model and one conversation with it.
pub struct Chat {
    model: Model,
    tokenizer: Tokenizer,
    settings: Settings,
    talk: Talk,
    /// Most tokens to draft ahead; 0 turns drafting off.
    drafts: usize,
    /// Answer tokens that came from drafts, so cost no pass of their own.
    pub drafted: u64,
    /// Without a clock, always draft up to `drafts`.
    clock: Option<Clock>,
    drafting: Drafting,
    start: u32,
    end: u32,
}

impl Chat {
    pub fn load<S: Source>(
        src: &mut S,
        context: usize,
        settings: Settings,
        progress: impl FnMut(u32),
    ) -> Result<Self, Error> {
        let mut s = Stream::new(src);
        let header = read_header(&mut s, true)?;
        if header.tokenizer_kind != "gpt2" || header.tokenizer_rules != "qwen2" {
            return Err("the model's tokenizer is not supported");
        }
        let model = Model::load(&mut s, &header, context, progress)?;
        s.finish()?;
        let tokenizer = Tokenizer::new(&header.tokens, &header.token_types, &header.merges)?;
        let special = "the model is not made for chatting";
        let start = tokenizer.find(b"<|im_start|>").ok_or(special)?;
        let end = tokenizer.find(b"<|im_end|>").ok_or(special)?;
        let talk = Talk::new(0, settings.seed);
        let mut chat = Chat { model, tokenizer, settings, talk, drafts: DRAFTS, drafted: 0, clock: None, drafting: Drafting::START, start, end };
        chat.reset();
        Ok(chat)
    }

    /// Forget the conversation.
    pub fn reset(&mut self) {
        self.model.release(self.talk.slot);
        self.talk.position = 0;
        self.talk.history.clear();
        self.talk.recent.clear();
        self.talk.pending.clear();
        self.turn("system", SYSTEM);
    }

    /// Add one finished message.
    fn turn(&mut self, role: &str, text: &str) {
        self.talk.pending.push(self.start);
        self.tokenizer.encode(role, &mut self.talk.pending);
        self.tokenizer.encode("\n", &mut self.talk.pending);
        self.tokenizer.encode(text, &mut self.talk.pending);
        self.talk.pending.push(self.end);
        self.tokenizer.encode("\n", &mut self.talk.pending);
    }

    /// Rows of the vocabulary scored exactly per token, see `model::SHORTLIST`. 0: all.
    pub fn set_shortlist(&mut self, rows: usize) {
        self.model.shortlist = rows;
    }

    /// Lets drafting learn whether it pays on this machine.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = Some(clock);
    }

    /// (tokens used, tokens available)
    pub fn usage(&self) -> (usize, usize) {
        (self.talk.position + self.talk.pending.len(), self.model.context)
    }

    /// Reads a question and the start of the answer, so that the scores for the
    /// answer's first token are in `logits(0)`. Some end if it stopped there.
    fn read(&mut self, text: &str, step: &mut impl FnMut(Step) -> bool) -> Option<End> {
        let Some(prompt) = self.prompt(text) else { return Some(End::Full) };
        // Read the question `BATCH` tokens per pass over the weights.
        for (i, part) in prompt.chunks(BATCH).enumerate() {
            let last = (i + 1) * BATCH >= prompt.len();
            self.model.steps_at(part, &places(self.talk.slot, self.talk.position)[..part.len()], last as usize);
            self.talk.position += part.len();
            self.talk.history.extend_from_slice(part);
            if !step(Step::Reading(i * BATCH + part.len(), prompt.len())) {
                self.close();
                return Some(End::Stopped);
            }
        }
        None
    }

    /// The tokens to read for a question: what is pending, the question, and the
    /// start of the answer. None if there is no room for them and an answer.
    fn prompt(&mut self, text: &str) -> Option<Vec<u32>> {
        let before = self.talk.pending.len();
        self.turn("user", text);
        self.talk.pending.push(self.start);
        self.tokenizer.encode("assistant", &mut self.talk.pending);
        self.tokenizer.encode("\n", &mut self.talk.pending);
        // Leave room for an answer.
        if self.talk.position + self.talk.pending.len() + 16 > self.model.context {
            self.talk.pending.truncate(before);
            return None;
        }
        Some(core::mem::take(&mut self.talk.pending))
    }

    /// Answer a message. `step` is told about progress and returns false to stop.
    pub fn ask(&mut self, text: &str, mut step: impl FnMut(Step) -> bool) -> End {
        if let Some(end) = self.read(text, &mut step) {
            return end;
        }
        // Each pass feeds the chosen token and a guess at the next few. The model's
        // own choice after each fed token is drawn as always, and the guesses are kept
        // only while they match it, so the answer is exactly what one token per pass
        // gives, with up to `BATCH` tokens for the cost of one pass.
        let (mut chosen, mut slot) = (None, 0);
        loop {
            let token = match chosen.take() {
                Some(t) => t,
                None => self.choose(slot),
            };
            if self.is_end(token) {
                self.close();
                return End::Finished;
            }
            let go_on = step(Step::Text(self.tokenizer.bytes(token)));
            self.remember(token);
            if self.talk.position == self.model.context {
                return End::Full;
            }
            let start = self.talk.position;
            self.talk.history.push(token);
            if go_on {
                let mut limit = self.drafts.min(self.model.context - start - 1);
                if self.clock.is_some() {
                    limit = self.drafting.best(limit);
                }
                let draft = self.draft(limit);
                self.talk.history.extend(draft);
            }
            let fed = self.talk.history.len() - start;
            let began = self.clock.map(|c| c());
            self.model.steps_at(&self.talk.history[start..], &places(self.talk.slot, start)[..fed], fed);
            if let (Some(clock), Some(began)) = (self.clock, began) {
                self.drafting.passed(fed, clock().saturating_sub(began));
            }
            let mut kept = 1;
            let end = loop {
                slot = kept - 1;
                if !go_on {
                    break Some(End::Stopped);
                }
                if kept == fed {
                    break None;
                }
                let t = self.choose(slot);
                if t != self.talk.history[start + kept] {
                    chosen = Some(t);
                    break None;
                }
                if self.is_end(t) {
                    break Some(End::Finished);
                }
                let go_on = step(Step::Text(self.tokenizer.bytes(t)));
                self.remember(t);
                self.drafted += 1;
                kept += 1;
                if !go_on {
                    break Some(End::Stopped);
                }
            };
            self.drafting.checked(fed - 1, kept - 1);
            self.talk.position = start + kept;
            self.talk.history.truncate(self.talk.position);
            if let Some(end) = end {
                self.close();
                return end;
            }
        }
    }

    /// Answers each question in a new conversation of its own, all at the same time,
    /// see `serve`. `step(i, text)` gets the parts of answer `i` and returns false to
    /// stop it.
    pub fn ask_all(&mut self, questions: &[&str], seed: u64, step: impl FnMut(usize, &[u8]) -> bool) -> Vec<End> {
        struct List<'a, F>(core::iter::Enumerate<core::slice::Iter<'a, &'a str>>, Vec<End>, F);
        impl<F: FnMut(usize, &[u8]) -> bool> Agents for List<'_, F> {
            fn next(&mut self) -> Option<(usize, String)> {
                self.0.next().map(|(i, q)| (i, String::from(*q)))
            }
            fn text(&mut self, i: usize, bytes: &[u8]) -> bool {
                (self.2)(i, bytes)
            }
            fn ended(&mut self, i: usize, end: End) {
                self.1[i] = end;
            }
        }
        let mut list = List(questions.iter().enumerate(), alloc::vec![End::Finished; questions.len()], step);
        self.serve(seed, &mut list);
        list.1
    }

    /// Answers agents, each in a new conversation of its own: one pass over the weights
    /// moves up to `BATCH` of them on by a token, so the weights are read once for all of
    /// them. Each answer is exactly what a new `Chat` with these settings and `seed` gives
    /// for its question. Agents may join at any time; it ends when none is left. The
    /// conversation before is forgotten, and a new one starts afterwards.
    pub fn serve(&mut self, seed: u64, host: &mut impl Agents) {
        self.reset();
        let mut agents: Vec<Agent> = Vec::new();
        loop {
            let mut new = Vec::new();
            while let Some((id, question)) = host.next() {
                match self.join(id, &question, seed, &agents, &new) {
                    Some(agent) => new.push(agent),
                    None => host.ended(id, End::Full),
                }
            }
            if !new.is_empty() {
                self.read_all(&mut new);
                agents.append(&mut new);
            }
            if agents.is_empty() {
                break;
            }
            let group = turn(&mut agents, |id| host.share(id));
            let mut fed = Vec::with_capacity(BATCH);
            for &(i, cost) in &group {
                let token = agents[i].next;
                agents[i].used += cost;
                core::mem::swap(&mut self.talk, &mut agents[i].talk);
                let end = if self.is_end(token) {
                    Some(End::Finished)
                } else {
                    let go_on = host.text(agents[i].id, self.tokenizer.bytes(token));
                    self.remember(token);
                    if !go_on {
                        Some(End::Stopped)
                    } else if !self.model.reserve(self.talk.slot, self.talk.position + 1) {
                        Some(End::Full)
                    } else {
                        None
                    }
                };
                core::mem::swap(&mut self.talk, &mut agents[i].talk);
                match end {
                    None => fed.push((i, token)),
                    Some(end) => {
                        self.model.release(agents[i].talk.slot);
                        host.ended(agents[i].id, end);
                        agents[i].over = true;
                    }
                }
            }
            if !fed.is_empty() {
                self.advance(&fed, &mut agents);
            }
            agents.retain(|a| !a.over);
        }
        self.talk = Talk::new(0, self.settings.seed);
        self.reset();
    }

    /// A new agent with its prompt, or None if there is no memory for one.
    fn join(&mut self, id: usize, question: &str, seed: u64, agents: &[Agent], new: &[Agent]) -> Option<Agent> {
        // Memory 0 belongs to the chat itself, which waits.
        let slot = (1..).find(|&s| agents.iter().chain(new).all(|a| a.talk.slot != s))?;
        let mut talk = Talk::new(slot, seed);
        core::mem::swap(&mut self.talk, &mut talk);
        self.reset();
        let prompt = self.prompt(question);
        core::mem::swap(&mut self.talk, &mut talk);
        let prompt = prompt.filter(|p| self.model.reserve(slot, p.len()))?;
        // It starts level with the others, not with a claim to what they had before.
        let used = agents.iter().map(|a| a.used).min().unwrap_or(0);
        Some(Agent { id, talk, prompt, next: 0, used, over: false })
    }

    /// Reads the prompts of new agents and chooses each one's first token. What all of
    /// them start with is read once and copied; the rest shares passes.
    fn read_all(&mut self, new: &mut [Agent]) {
        let (first, others) = new.split_first().expect("somebody is new");
        let same = |a: &Agent| first.prompt.iter().zip(&a.prompt).take_while(|(a, b)| a == b).count().min(a.prompt.len() - 1);
        let shared = others.iter().map(same).min().unwrap_or(usize::MAX).min(first.prompt.len() - 1);
        let feed = |model: &mut Model, list: &[(u32, (usize, usize))]| {
            for part in list.chunks(BATCH) {
                let (tokens, at): (Vec<u32>, Vec<(usize, usize)>) = part.iter().copied().unzip();
                model.steps_at(&tokens, &at, 0);
            }
        };
        let of = |a: &Agent, range: core::ops::Range<usize>| range.map(|p| (a.prompt[p], (a.talk.slot, p))).collect::<Vec<_>>();
        feed(&mut self.model, &of(first, 0..shared));
        for a in others.iter() {
            self.model.copy_talk(first.talk.slot, a.talk.slot, shared);
        }
        feed(&mut self.model, &new.iter().flat_map(|a| of(a, shared..a.prompt.len() - 1)).collect::<Vec<_>>());
        for a in new.iter_mut() {
            a.talk.position = a.prompt.len() - 1;
            a.talk.history.extend_from_slice(&a.prompt[..a.prompt.len() - 1]);
        }
        // The last token of each prompt gives the scores for the first of the answer.
        for from in (0..new.len()).step_by(BATCH) {
            let fed: Vec<(usize, u32)> = (from..new.len().min(from + BATCH)).map(|i| (i, new[i].prompt[new[i].prompt.len() - 1])).collect();
            self.advance(&fed, new);
        }
    }

    /// One pass that feeds each agent listed its token, up to `BATCH` of them, and
    /// chooses the token after it.
    fn advance(&mut self, fed: &[(usize, u32)], agents: &mut [Agent]) {
        let (tokens, at): (Vec<u32>, Vec<(usize, usize)>) = fed.iter().map(|&(i, t)| (t, (agents[i].talk.slot, agents[i].talk.position))).unzip();
        self.model.steps_at(&tokens, &at, tokens.len());
        for (j, &(i, token)) in fed.iter().enumerate() {
            core::mem::swap(&mut self.talk, &mut agents[i].talk);
            self.talk.history.push(token);
            self.talk.position += 1;
            let next = self.choose(j);
            core::mem::swap(&mut self.talk, &mut agents[i].talk);
            agents[i].next = next;
        }
    }

    fn is_end(&self, token: u32) -> bool {
        token == self.end || self.tokenizer.bytes(token) == b"<|endoftext|>"
    }

    fn remember(&mut self, token: u32) {
        self.talk.recent.push(token);
        if self.talk.recent.len() > MEMORY {
            self.talk.recent.remove(0);
        }
    }

    /// Up to `limit` tokens that may come next: what followed the latest earlier
    /// place where the last 3 tokens appeared. Answers often repeat names and code
    /// from the question and from themselves; shorter matches were mostly wrong.
    fn draft(&self, limit: usize) -> Vec<u32> {
        const N: usize = 3;
        let h = &self.talk.history;
        if limit == 0 || h.len() <= N {
            return Vec::new();
        }
        let tail = &h[h.len() - N..];
        match (0..h.len() - N).rev().find(|&i| &h[i..i + N] == tail) {
            Some(at) => h[at + N..].iter().take(limit).copied().collect(),
            None => Vec::new(),
        }
    }

    /// The answer still needs its end marker.
    fn close(&mut self) {
        self.talk.pending.push(self.end);
        self.tokenizer.encode("\n", &mut self.talk.pending);
    }

    /// Pick the next token from the model's scores after the `slot`-th fed token.
    fn choose(&mut self, slot: usize) -> u32 {
        // Unused entries at the end of the vocabulary never make sense.
        let known = self.tokenizer.len();
        let logits = &mut self.model.logits(slot)[..known];
        for (i, &t) in self.talk.recent.iter().enumerate() {
            if !self.talk.recent[..i].contains(&t) {
                let v = &mut logits[t as usize];
                *v = if *v > 0.0 { *v / self.settings.repeat_penalty } else { *v * self.settings.repeat_penalty };
            }
        }
        let count = if self.settings.temperature > 0.0 { self.settings.top_k.max(1) } else { 1 };
        let mut best = top_by_blocks(logits, count);
        if best.len() == 1 {
            return best[0].0;
        }
        let max = best[0].1;
        let mut total = 0.0;
        for (_, v) in &mut best {
            *v = libm::expf((*v - max) / self.settings.temperature);
            total += *v;
        }
        // Keep the most likely tokens that together reach `top_p`.
        let (mut kept, mut sum) = (0, 0.0);
        while kept < best.len() && sum < self.settings.top_p * total {
            sum += best[kept].1;
            kept += 1;
        }
        let mut pick = (self.talk.rng.uniform() + 1.0) / 2.0 * sum;
        for &(t, v) in &best[..kept] {
            pick -= v;
            if pick <= 0.0 {
                return t;
            }
        }
        best[0].0
    }

    /// Tokens of a text, and the `count` most likely next tokens after it.
    /// Starts a new conversation. For checking against other implementations.
    pub fn inspect(&mut self, raw: &str, count: usize) -> (Vec<u32>, Vec<(u32, f32)>) {
        let mut tokens = Vec::new();
        self.tokenizer.encode(raw, &mut tokens);
        let shortlist = core::mem::replace(&mut self.model.shortlist, 0);
        for (i, &t) in tokens.iter().enumerate() {
            self.model.step(t, i, i + 1 == tokens.len());
        }
        self.model.shortlist = shortlist;
        self.reset();
        let best = top(self.model.logits(0), count);
        (tokens, best)
    }

    pub fn token_bytes(&self, token: u32) -> &[u8] {
        self.tokenizer.bytes(token)
    }
}

/// The `count` highest values with their positions, highest first.
/// The same as `top`, faster: the `count` largest values all lie in blocks whose
/// largest value is at least the `count`-th largest block maximum, so only those
/// blocks are searched.
fn top_by_blocks(values: &[f32], count: usize) -> Vec<(u32, f32)> {
    const BLOCK: usize = 64;
    let maxima: Vec<f32> = values.chunks(BLOCK).map(ops::max).collect();
    let Some(&(_, least)) = top(&maxima, count).last() else { return Vec::new() };
    let mut best: Vec<(u32, f32)> = Vec::with_capacity(count + 1);
    for (b, block) in values.chunks(BLOCK).enumerate().filter(|&(b, _)| maxima[b] >= least) {
        for (i, &v) in block.iter().enumerate() {
            if best.len() < count || v > best[best.len() - 1].1 {
                let at = best.partition_point(|x| x.1 >= v);
                best.insert(at, ((b * BLOCK + i) as u32, v));
                best.truncate(count);
            }
        }
    }
    best
}

fn top(values: &[f32], count: usize) -> Vec<(u32, f32)> {
    let mut best: Vec<(u32, f32)> = Vec::with_capacity(count + 1);
    for (i, &v) in values.iter().enumerate() {
        if best.len() < count || v > best[best.len() - 1].1 {
            let at = best.partition_point(|b| b.1 >= v);
            best.insert(at, (i as u32, v));
            best.truncate(count);
        }
    }
    best
}

#[cfg(test)]
mod tests;
