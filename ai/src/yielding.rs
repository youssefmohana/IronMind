//! Do other jobs slow the language model down? A model waits for memory most of the
//! time, so programs that keep the memory busy take its speed even on cores of their
//! own, and no budget of processor time shows that. So this tries it out: now and then
//! the others are held back for a moment while the model writes. If it gets much faster,
//! they stay held back for a while.

/// All times are in microseconds.
const SECOND: u64 = 1_000_000;
/// Until a change of what runs has reached every core.
const SETTLE: u64 = 20_000;
/// The shortest time in which the model's speed is measured.
const WINDOW: u64 = 150_000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    /// The others run. Nothing is measured.
    Open,
    /// They run, and the model's speed beside them is measured.
    Beside,
    /// They are held back, to compare.
    Alone,
    /// They are held back because it helped.
    Held,
}

pub struct Yielding {
    state: State,
    began: u64,
    /// The first token that counts since then, or 0, and how many came after it.
    from: u64,
    tokens: u64,
    /// Time per token beside the others.
    beside: u64,
    open_for: u64,
    held_for: u64,
    others: u32,
}

impl Yielding {
    pub const fn new() -> Self {
        Yielding { state: State::Open, began: 0, from: 0, tokens: 0, beside: 0, open_for: 0, held_for: 4 * SECOND, others: 0 }
    }

    /// The model stops writing for now: the time until its next token says nothing.
    pub fn rest(&mut self) {
        self.from = 0;
    }

    /// Whether it was found that the others slow the model down.
    pub fn found(&self) -> bool {
        self.state == State::Held
    }

    /// Whether they are held back now, as found or to compare.
    pub fn holds(&self) -> bool {
        matches!(self.state, State::Alone | State::Held)
    }

    fn go(&mut self, state: State, now: u64) {
        (self.state, self.began, self.from) = (state, now, 0);
    }

    /// Time per token, once enough of them came in this state.
    fn measured(&mut self, now: u64) -> Option<u64> {
        if now < self.began + SETTLE {
            return None;
        }
        if self.from == 0 {
            (self.from, self.tokens) = (now, 0);
            return None;
        }
        self.tokens += 1;
        let took = now - self.from;
        (self.tokens >= 2 && took >= WINDOW).then(|| took / self.tokens)
    }

    /// The model wrote a token. `others` stands for the jobs that run beside it, 0 for
    /// none. Returns whether to hold them back from now on, if that changes.
    pub fn token(&mut self, now: u64, others: u32) -> Option<bool> {
        if others != self.others {
            // Who is new may be worse than who was there before.
            (self.others, self.open_for) = (others, 0);
        }
        if others == 0 {
            let held = self.holds();
            self.go(State::Open, now);
            return held.then_some(false);
        }
        match self.state {
            State::Open => {
                if now >= self.began + self.open_for {
                    self.go(State::Beside, now);
                }
                None
            }
            State::Beside => {
                self.beside = self.measured(now)?;
                self.go(State::Alone, now);
                Some(true)
            }
            State::Alone => {
                let alone = self.measured(now)?;
                if alone * 3 <= self.beside * 2 {
                    self.go(State::Held, now);
                    return None;
                }
                self.open_for = (self.open_for * 2).clamp(SECOND, 16 * SECOND);
                self.held_for = 4 * SECOND;
                self.go(State::Open, now);
                Some(false)
            }
            State::Held => {
                if now < self.began + self.held_for {
                    return None;
                }
                self.held_for = (self.held_for * 2).min(64 * SECOND);
                self.go(State::Beside, now);
                Some(false)
            }
        }
    }
}

impl Default for Yielding {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes for `seconds`: a token takes `alone` µs with the others held back and `beside`
    /// µs next to them. Returns the tokens written and the time the others were held back.
    fn write(y: &mut Yielding, now: &mut u64, held: &mut bool, seconds: u64, alone: u64, beside: u64, others: u32) -> (u64, u64) {
        let (end, mut tokens, mut back) = (*now + seconds * SECOND, 0, 0);
        while *now < end {
            let took = if *held { alone } else { beside };
            *now += took;
            back += if *held { took } else { 0 };
            tokens += 1;
            if let Some(h) = y.token(*now, others) {
                *held = h;
            }
        }
        (tokens, back)
    }

    #[test]
    fn harmful_jobs_are_held_back() {
        let (mut y, mut now, mut held) = (Yielding::new(), SECOND, false);
        let (tokens, _) = write(&mut y, &mut now, &mut held, 60, 25_000, 190_000, 7);
        assert!(y.found());
        // Without this it would be 316, alone 2,400.
        assert!(tokens > 2000, "{tokens}");
        // Once they are gone, or do no harm any more, they are let go.
        let (_, back) = write(&mut y, &mut now, &mut held, 200, 25_000, 25_000, 7);
        assert!(!held && back < 70 * SECOND, "{back}");
    }

    #[test]
    fn harmless_jobs_lose_little() {
        let (mut y, mut now, mut held) = (Yielding::new(), SECOND, false);
        let (_, back) = write(&mut y, &mut now, &mut held, 60, 25_000, 27_000, 7);
        assert!(back < 60 * SECOND / 25, "{back}");
        // A new job is looked at soon.
        write(&mut y, &mut now, &mut held, 1, 25_000, 190_000, 8);
        assert!(y.found());
    }

    #[test]
    fn nobody_beside_and_pauses_change_nothing() {
        let (mut y, mut now, mut held) = (Yielding::new(), SECOND, false);
        assert_eq!(write(&mut y, &mut now, &mut held, 10, 25_000, 25_000, 0).1, 0);
        // An hour between two answers is not a slow token.
        for _ in 0..50 {
            y.rest();
            now += 3600 * SECOND;
            write(&mut y, &mut now, &mut held, 1, 25_000, 27_000, 7);
            assert!(!y.found());
        }
    }
}
