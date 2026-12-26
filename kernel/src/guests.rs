//! What sandboxed apps share with people: their windows, their questions for
//! permission, and a report of what they did. Apps run as jobs; this is the only
//! place where they and the desktop or a shell meet.
//!
//! An app cannot answer its own question: answers come from the desktop, which draws
//! the question itself, or from `iron allow` in a shell.

use crate::cpu::{self, Global};
use crate::sched::{self, kernel_call};
use crate::{log, storage, users};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use ui::{Allow, AppReport, Question};
use wasm::{Fault, Right};

/// What each user allowed for good, one file per user that only root reads.
const ALLOWED: &str = "/apps/allowed";
/// Windows at a time, as many as the desktop has room for.
const WINDOWS: usize = ui::GUESTS;
/// Things a person did that the app has not taken yet.
const EVENTS: usize = 64;
/// Shortest time between two pictures of one app, in ms.
const PAUSE: u64 = 33;
/// An unanswered question is a no.
const PATIENCE: u64 = 120_000;
/// Time to end after its window was closed.
const GOODBYE: u64 = 3000;
const REPORTS: usize = 8;
const CALLS: usize = 64;

struct Guest {
    job: u32,
    list: Vec<u8>,
    version: u64,
    shown_at: u64,
    events: VecDeque<Vec<u8>>,
    closed_at: Option<u64>,
}

struct Asked {
    uid: u16,
    answer: Option<Allow>,
    question: Question,
}

static GUESTS: Global<Vec<Guest>> = Global::new(Vec::new());
static ASKED: Global<Vec<Asked>> = Global::new(Vec::new());
static DID: Global<Vec<AppReport>> = Global::new(Vec::new());
/// Goes up with everything that the desktop should look at.
static NEWS: AtomicU64 = AtomicU64::new(0);
static NUMBER: AtomicU64 = AtomicU64::new(0);

pub fn news() -> u64 {
    NEWS.load(Ordering::Relaxed)
}

fn changed() {
    NEWS.fetch_add(1, Ordering::Relaxed);
}

// ---- Windows, called by the app's job

pub fn show(job: u32, list: &[u8]) -> Result<(), Fault> {
    if !cfg!(feature = "desktop") {
        return Err(Fault::NotSupported);
    }
    // Checked here, so that the desktop only ever sees a list that is well formed.
    panel::decode(list).map_err(|_| Fault::Invalid)?;
    let now = cpu::uptime_ms();
    let last = GUESTS.with(|g| g.iter().find(|g| g.job == job).map_or(0, |g| g.shown_at));
    if now < last + PAUSE {
        sched::sleep((last + PAUSE - now).div_ceil(10));
    }
    let now = cpu::uptime_ms();
    kernel_call(|| {
        prune();
        let copy = list.to_vec();
        GUESTS.with(|g| {
            if let Some(g) = g.iter_mut().find(|g| g.job == job) {
                (g.list, g.version, g.shown_at) = (copy, g.version + 1, now);
                return Ok(());
            }
            if g.len() >= WINDOWS {
                return Err(Fault::Full);
            }
            g.push(Guest { job, list: copy, version: 1, shown_at: now, events: VecDeque::new(), closed_at: None });
            Ok(())
        })
    })?;
    changed();
    Ok(())
}

/// What a person did next, or nothing after `ms` (below 0: no limit).
pub fn wait(job: u32, ms: i32) -> Vec<u8> {
    let until = (ms >= 0).then(|| cpu::uptime_ms() + ms as u64);
    // In the app's own memory: a job that is stopped here must not leave any behind.
    let mut event = alloc::vec![0; panel::MAX_TEXT + 16];
    loop {
        let len = kernel_call(|| {
            let next = GUESTS.with(|g| g.iter_mut().find(|g| g.job == job)?.events.pop_front());
            next.map(|e| {
                event[..e.len()].copy_from_slice(&e);
                e.len()
            })
        });
        if let Some(len) = len {
            event.truncate(len);
            return event;
        }
        let now = cpu::uptime_ms();
        let left = until.map_or(1000, |u| u.saturating_sub(now));
        if left == 0 {
            return Vec::new();
        }
        // `event` wakes it at once; the limit covers one that came in between.
        sched::sleep(left.div_ceil(10).min(20));
    }
}

/// Forget the windows of apps that ended, and end those that outstay their welcome.
fn prune() {
    let now = cpu::uptime_ms();
    let mut late = Vec::new();
    GUESTS.with(|g| {
        g.retain(|g| sched::is_active(g.job));
        late.extend(g.iter().filter(|g| g.closed_at.is_some_and(|t| now > t + GOODBYE)).map(|g| g.job));
    });
    for job in late {
        let _ = sched::kill(job);
    }
}

// ---- Windows, called by the desktop

/// (job, version) of each open window.
pub fn windows() -> Vec<(u32, u64)> {
    prune();
    GUESTS.with(|g| g.iter().filter(|g| g.closed_at.is_none()).map(|g| (g.job, g.version)).collect())
}

pub fn list(job: u32) -> Vec<u8> {
    GUESTS.with(|g| g.iter().find(|g| g.job == job).map_or(Vec::new(), |g| g.list.clone()))
}

pub fn event(job: u32, event: Vec<u8>) {
    let close = event.first() == Some(&0);
    GUESTS.with(|g| {
        let Some(g) = g.iter_mut().find(|g| g.job == job) else { return };
        if close {
            g.closed_at = Some(cpu::uptime_ms());
        } else if g.events.len() >= EVENTS {
            return; // it does not listen; closing still works
        }
        g.events.push_back(event);
    });
    sched::wake_job(job);
}

// ---- Permission

fn file(uid: u16) -> String {
    format!("{ALLOWED}/{uid}")
}

fn line(app: &str, right: Right, on: &str) -> String {
    format!("{app}\t{}\t{on}", right.name())
}

fn allowed(uid: u16) -> String {
    storage::system_read(&file(uid)).ok().and_then(|d| String::from_utf8(d).ok()).unwrap_or_default()
}

/// Whether the user of the current job lets it do this. Asks, if they never said "always".
pub fn permit(job: u32, app: &str, right: Right, on: &str, why: &str) -> bool {
    let uid = sched::current_user();
    let line = line(app, right, on);
    if kernel_call(|| allowed(uid).lines().any(|l| l == line)) {
        return true;
    }
    let id = NUMBER.fetch_add(1, Ordering::Relaxed) as u32 + 1;
    let until = cpu::uptime_ms() + PATIENCE;
    kernel_call(|| {
        let question = Question { id, job, app: app.into(), wants: right.words(on), why: why.into(), direct: right == Right::Direct };
        log!("[app {job}] {app} asks to {}. Answer: iron allow {id} once | always | no", question.wants);
        ASKED.with(|a| a.push(Asked { uid, answer: None, question }));
    });
    changed();
    let answer = loop {
        let answer = ASKED.with(|a| a.iter().find(|a| a.question.id == id).and_then(|a| a.answer));
        if answer.is_some() || cpu::uptime_ms() >= until {
            break answer;
        }
        sched::sleep(20);
    };
    kernel_call(|| ASKED.with(|a| a.retain(|a| a.question.id != id)));
    changed();
    if answer == Some(Allow::Always) {
        let saved = kernel_call(|| {
            storage::system_folder(ALLOWED, fs::ROOT, 0)?;
            storage::system_write(&file(uid), (allowed(uid) + &line + "\n").as_bytes())
        });
        if let Err(e) = saved {
            log!("[app {job}] allowed this once, it could not be kept: {e}");
        }
    }
    matches!(answer, Some(Allow::Once | Allow::Always))
}

/// The questions that `uid` may answer, the oldest first.
pub fn questions(uid: u16) -> Vec<Question> {
    ASKED.with(|a| {
        a.retain(|a| sched::is_active(a.question.job));
        a.iter().filter(|a| a.answer.is_none() && (uid == fs::ROOT || a.uid == uid)).map(|a| a.question.clone()).collect()
    })
}

pub fn answer(uid: u16, id: u32, answer: Allow) -> Result<(), &'static str> {
    let job = ASKED.with(|a| {
        let a = a.iter_mut().find(|a| a.question.id == id && a.answer.is_none()).ok_or("no app asks this, see: iron allow")?;
        if uid != fs::ROOT && uid != a.uid {
            return Err("somebody else started that app");
        }
        a.answer = Some(answer);
        Ok(a.question.job)
    })?;
    sched::wake_job(job);
    changed();
    Ok(())
}

/// (app, right, on what) that `uid` allowed for good.
pub fn kept(uid: u16) -> Vec<(String, String, String)> {
    let split = |l: &str| {
        let mut parts = l.split('\t').map(String::from);
        Some((parts.next()?, parts.next()?, parts.next()?))
    };
    allowed(uid).lines().filter_map(split).collect()
}

/// Take back what `uid` allowed an app for good. Returns how much that was.
pub fn forget(uid: u16, app: &str) -> Result<usize, &'static str> {
    let all = allowed(uid);
    let of = |l: &&str| l.split('\t').next() == Some(app);
    let n = all.lines().filter(of).count();
    if n > 0 {
        let rest: String = all.lines().filter(|l| !of(l)).flat_map(|l| [l, "\n"]).collect();
        storage::system_write(&file(uid), rest.as_bytes())?;
    }
    Ok(n)
}

// ---- What apps did

/// An app starts: keep a report about it, and only of the last few.
pub fn begin(job: u32, app: &str) {
    kernel_call(|| {
        // Everything that is kept comes from in here: the app's own memory is another's soon.
        let user = users::name(sched::current_user());
        // All of its room now: `called` runs millions of times and must not look for any.
        let report = AppReport { job, app: app.into(), user, rights: Vec::with_capacity(16), calls: Vec::with_capacity(CALLS), active: true };
        DID.with(|d| {
            if d.len() >= REPORTS {
                d.remove(0);
            }
            d.push(report);
        });
    });
}

pub fn decided(job: u32, right: Right, on: &str, yes: bool) {
    let text = right.words(on);
    kernel_call(|| {
        let text = text.clone();
        DID.with(|d| {
            if let Some(r) = d.iter_mut().find(|r| r.job == job).filter(|r| r.rights.len() < 16) {
                r.rights.push((text, yes));
            }
        });
    });
}

pub fn called(job: u32, name: &'static str, refused: bool) {
    DID.with(|d| {
        let Some(r) = d.iter_mut().rev().find(|r| r.job == job) else { return };
        let known = r.calls.len();
        match r.calls.iter_mut().find(|c| core::ptr::eq(c.0, name)) {
            Some(c) => (c.1, c.2) = (c.1 + 1, c.2 + refused as u64),
            None if known < CALLS => r.calls.push((name, 1, refused as u64)),
            None => {}
        }
    });
}

/// The newest first.
pub fn reports() -> Vec<AppReport> {
    let mut list: Vec<AppReport> = DID.with(|d| d.iter().rev().cloned().collect());
    list.iter_mut().for_each(|r| r.active = sched::is_active(r.job));
    list
}
