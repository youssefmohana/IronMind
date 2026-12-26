//! Shell sessions. Each runs the shell of the `sh` crate in its own task, with its
//! own memory: one for the serial console, one for the desktop's terminal, and one
//! for the commands of other machines (see `team`).
//!
//! A front end (a kernel task) hands a typed line to its session, then collects the
//! output while the session runs it. Output waits in a fixed buffer, and a session
//! that fills it sleeps until the front end has taken it.

use crate::cpu::{self, Global};
use crate::sched;
use crate::{agents, chat, console, interrupts, iron, memory, pci, shell, smp, storage, team, users};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use sh::{Changed, Facts, Held, Item, Os, Shell};

pub const SERIAL: usize = 0;
/// Without a desktop there is no such session.
pub const WINDOW: usize = if cfg!(feature = "desktop") { 1 } else { usize::MAX };
/// For other machines of the team. It runs as guest.
pub const REMOTE: usize = if cfg!(feature = "desktop") { 2 } else { 1 };
/// What other machines may not do here, even where a guest may.
const NOT_REMOTE: [&str; 12] =
    ["iron", "su", "passwd", "useradd", "userdel", "format", "reboot", "shutdown", "poweroff", "team", "tell", "dmesg"];
/// What works at once and not through files, so `try` must not pretend to hold it.
const NOT_HELD: [&str; 10] = ["iron", "su", "passwd", "useradd", "userdel", "format", "team", "tell", "reboot", "shutdown"];
const OUT: usize = 32 << 10;
const LINE: usize = 4096;
const NAME: usize = 256;

struct Link {
    line: [u8; LINE],
    line_len: usize,
    /// A line waits to be run.
    waiting: bool,
    /// A line is being run.
    running: bool,
    /// Forget an unfinished command.
    cancel: bool,
    out: [u8; OUT],
    out_start: usize,
    out_len: usize,
    folder: [u8; NAME],
    folder_len: usize,
    /// A file or app the user wants to see, for the desktop.
    open: [u8; NAME],
    open_len: usize,
    /// The command goes on in the next line.
    more: bool,
    /// The user typed `exit`.
    exit: bool,
    width: usize,
    /// The running command waits for a password: show nothing that is typed.
    secret: bool,
    user: [u8; 32],
    user_len: usize,
}

impl Link {
    const EMPTY: Link = Link {
        line: [0; LINE],
        line_len: 0,
        waiting: false,
        running: false,
        cancel: false,
        out: [0; OUT],
        out_start: 0,
        out_len: 0,
        folder: [0; NAME],
        folder_len: 0,
        open: [0; NAME],
        open_len: 0,
        more: false,
        exit: false,
        width: 80,
        secret: false,
        user: [0; 32],
        user_len: 0,
    };
}

static LINKS: Global<[Link; sched::SESSIONS]> = Global::new([Link::EMPTY; sched::SESSIONS]);
static STOP: [AtomicBool; sched::SESSIONS] = [const { AtomicBool::new(false) }; sched::SESSIONS];
/// The session has output or finished a line.
static NEWS: [AtomicBool; sched::SESSIONS] = [const { AtomicBool::new(false) }; sched::SESSIONS];
/// Seconds since 1970 at boot.
static BOOT_CLOCK: AtomicU64 = AtomicU64::new(0);

pub fn set_boot_clock(seconds: u64) {
    BOOT_CLOCK.store(seconds, Ordering::Relaxed);
}

// ---- For the front ends

/// What a front end needs to know.
pub struct State {
    pub running: bool,
    pub more: bool,
    pub exit: bool,
    pub folder: String,
    pub open: Option<String>,
    /// Asking for a password: send it with `answer`, and do not show it.
    pub secret: bool,
    pub user: String,
}

/// Run a line. Fails while the last one still runs.
pub fn send(n: usize, line: &str, width: usize) -> Result<(), &'static str> {
    if line.len() > LINE {
        return Err("the line is too long");
    }
    LINKS.with(|l| {
        let link = &mut l[n];
        if link.running {
            return Err("the shell is busy");
        }
        link.line[..line.len()].copy_from_slice(line.as_bytes());
        (link.line_len, link.waiting, link.running, link.width) = (line.len(), true, true, width.clamp(20, 400));
        Ok(())
    })?;
    STOP[n].store(false, Ordering::Relaxed);
    sched::wake_session(n);
    Ok(())
}

/// Show `name` as the session's user, until the session itself says.
pub fn set_user_name(n: usize, name: &str) {
    let bytes = &name.as_bytes()[..name.len().min(32)];
    LINKS.with(|l| {
        l[n].user[..bytes.len()].copy_from_slice(bytes);
        l[n].user_len = bytes.len();
    });
}

/// The line a running command asked for with `secret`.
pub fn answer(n: usize, line: &str) -> Result<(), &'static str> {
    if line.len() > LINE {
        return Err("the line is too long");
    }
    LINKS.with(|l| {
        let link = &mut l[n];
        if !link.secret {
            return Err("nothing is asking");
        }
        link.line[..line.len()].copy_from_slice(line.as_bytes());
        (link.line_len, link.waiting, link.secret) = (line.len(), true, false);
        Ok(())
    })?;
    sched::wake_session(n);
    Ok(())
}

/// Stop what runs, like Ctrl+C. Without anything running, forget an unfinished command.
pub fn interrupt(n: usize) {
    LINKS.with(|l| {
        if !l[n].running {
            (l[n].cancel, l[n].more) = (true, false);
        }
    });
    STOP[n].store(true, Ordering::Relaxed);
    sched::wake(sched::session_task(n));
}

/// Move the output into `into`, and tell how the session is doing.
pub fn take(n: usize, into: &mut Vec<u8>) -> State {
    NEWS[n].store(false, Ordering::Relaxed);
    let state = LINKS.with(|l| {
        let link = &mut l[n];
        let end = (link.out_start + link.out_len).min(OUT);
        into.extend_from_slice(&link.out[link.out_start..end]);
        into.extend_from_slice(&link.out[..link.out_len - (end - link.out_start)]);
        (link.out_start, link.out_len) = (0, 0);
        let open = (link.open_len > 0).then(|| String::from_utf8_lossy(&link.open[..link.open_len]).into_owned());
        link.open_len = 0;
        State {
            running: link.running,
            more: link.more,
            exit: core::mem::take(&mut link.exit),
            // Before the session starts, it is at the top.
            folder: match link.folder_len {
                0 => String::from("/"),
                len => String::from_utf8_lossy(&link.folder[..len]).into_owned(),
            },
            open,
            secret: link.secret,
            user: match link.user_len {
                0 => String::from("root"),
                len => String::from_utf8_lossy(&link.user[..len]).into_owned(),
            },
        }
    });
    // It may wait for room.
    sched::wake(sched::session_task(n));
    state
}

pub fn news(n: usize) -> bool {
    NEWS[n].load(Ordering::Relaxed)
}

fn tell(n: usize) {
    NEWS[n].store(true, Ordering::Relaxed);
    if n == SERIAL {
        sched::wake(sched::SHELL);
    }
    if n == REMOTE {
        sched::wake(sched::TEAM);
    }
}

// ---- The session itself

pub extern "C" fn task() -> ! {
    let n = sched::current_session().expect("a session");
    sched::set_session_held(n, 0);
    let mut os = Kernel { n, users: Vec::from([sched::session_user(n)]), switched: true, said: Vec::new() };
    LINKS.with(|l| {
        l[n].folder[0] = b'/';
        l[n].folder_len = 1;
    });
    if let Some(reason) = sched::session_crash(n) {
        let text = format!("\nshell: it crashed and was started again ({})\n", reason.as_str());
        os.put(text.as_bytes());
        LINKS.with(|l| (l[n].running, l[n].waiting, l[n].more) = (false, false, false));
        tell(n);
    }
    let mut shell = Shell::new(n == WINDOW);
    // The last command, for `??`.
    let mut last = String::new();
    loop {
        if core::mem::take(&mut os.switched) {
            os.take_user(&mut shell);
        }
        // Waking up does not mean that a line came: the desktop also wakes the
        // session when it takes output.
        let waiting = || LINKS.with(|l| l[n].waiting);
        while !waiting() {
            sched::block_unless(waiting);
        }
        let (text, width, cancel) = LINKS.with(|l| {
            let link = &mut l[n];
            link.waiting = false;
            let text = String::from_utf8_lossy(&link.line[..link.line_len]).into_owned();
            (text, link.width, core::mem::take(&mut link.cancel))
        });
        if cancel {
            shell.cancel();
        }
        shell.width = width;
        shell.set_host(&team::name().unwrap_or_else(|| "ironmind".into()));
        let why = text.trim().strip_prefix("??").filter(|_| n != REMOTE && !shell.unfinished()).map(str::trim);
        let go = match why {
            Some(more) => {
                let answer = iron::explain(&mut os, &last, more);
                os.put(&answer.unwrap_or_else(|e| format!("??: {e}\n")).into_bytes());
                true
            }
            None => {
                os.said.clear();
                last.clone_from(&text);
                shell.line(&text, &mut os)
            }
        };
        let back = !go && os.users.len() > 1;
        if back {
            // Leaving `su`: back to who came before, in the same shell.
            os.users.pop();
            os.take_user(&mut shell);
            os.put(format!("back to {}\n", users::name(*os.users.last().unwrap_or(&0))).as_bytes());
        } else if !go {
            shell = Shell::new(n == WINDOW);
            os.users = Vec::from([users::first_user(n)]);
            os.take_user(&mut shell);
        } else if core::mem::take(&mut os.switched) {
            os.take_user(&mut shell);
        }
        let folder = shell.folder().as_bytes();
        let folder = &folder[..folder.len().min(NAME)];
        LINKS.with(|l| {
            let link = &mut l[n];
            link.folder[..folder.len()].copy_from_slice(folder);
            link.folder_len = folder.len();
            (link.more, link.exit, link.running) = (shell.unfinished(), !go && !back, false);
        });
        tell(n);
    }
}

pub struct Kernel {
    n: usize,
    /// Who the session runs as, last; earlier ones are those `su` came from.
    users: Vec<u16>,
    /// `users` changed during the line.
    switched: bool,
    /// The end of what the last command printed.
    said: Vec<u8>,
}

/// Bytes of it.
const SAID: usize = 1500;

fn text(e: &str) -> String {
    e.to_string()
}

impl Kernel {
    /// The end of what the last command printed, for a question.
    pub fn said(&self) -> String {
        String::from_utf8_lossy(&self.said).into_owned()
    }

    /// Make the session and its shell run as the last of `users`.
    fn take_user(&mut self, shell: &mut Shell) {
        let uid = *self.users.last().unwrap_or(&0);
        sched::set_session_user(self.n, uid);
        let name = users::name(uid);
        shell.set_user(&name, uid, &users::home(uid));
        set_user_name(self.n, &name);
    }

    /// Ask the front end for a line it does not show, such as a password.
    /// `None` after Ctrl+C.
    fn secret(&mut self, prompt: &str) -> Option<String> {
        self.put(prompt.as_bytes());
        let n = self.n;
        LINKS.with(|l| (l[n].secret, l[n].waiting) = (true, false));
        tell(n);
        let ready = || LINKS.with(|l| l[n].waiting) || STOP[n].load(Ordering::Relaxed);
        while !ready() {
            sched::block_unless(ready);
        }
        self.put(b"\n");
        LINKS.with(|l| {
            let link = &mut l[n];
            link.secret = false;
            if STOP[n].load(Ordering::Relaxed) || !link.waiting {
                return None;
            }
            link.waiting = false;
            Some(String::from_utf8_lossy(&link.line[..link.line_len]).into_owned())
        })
    }

    fn me(&self) -> u16 {
        *self.users.last().unwrap_or(&0)
    }

    fn su(&mut self, target: &str) -> Result<String, String> {
        let uid = users::uid(target).ok_or("no such user, see: users")?;
        if self.me() != fs::ROOT {
            if !users::has_password(target) {
                return Err(format!("{target} has no password yet, so only root can become {target}"));
            }
            let password = self.secret("Password: ").ok_or("stopped")?;
            if !users::check(target, &password) {
                // Slow down guessing.
                self.sleep(2000);
                return Err("wrong password".into());
            }
        }
        if self.users.len() >= 8 {
            return Err("too many su in a row, exit first".into());
        }
        self.users.push(uid);
        self.switched = true;
        Ok(format!("now {target}, exit to go back\n"))
    }

    fn passwd(&mut self, target: Option<&String>) -> Result<String, String> {
        let me = users::name(self.me());
        let target = target.cloned().unwrap_or(me.clone());
        if self.me() != fs::ROOT {
            if target != me {
                return Err("only root sets other users' passwords".into());
            }
            if users::has_password(&me) {
                let old = self.secret("Current password: ").ok_or("stopped")?;
                if !users::check(&me, &old) {
                    self.sleep(2000);
                    return Err("wrong password".into());
                }
            }
        }
        users::uid(&target).ok_or("no such user")?;
        let new = self.secret(&format!("New password for {target}: ")).ok_or("stopped")?;
        let again = self.secret("Again: ").ok_or("stopped")?;
        if new != again {
            return Err("the two passwords differ, nothing changed".into());
        }
        users::set_password(&target, &new)?;
        let note = if target == "root" { ", new shells now start as guest" } else { "" };
        Ok(format!("password set for {target}{note}\n"))
    }

    /// An entry as the shell sees it, with its owner's name.
    fn item(e: fs::Entry, names: &[(u16, String)]) -> Item {
        let owner = names.iter().find(|(u, _)| *u == e.owner).map_or_else(|| e.owner.to_string(), |(_, n)| n.clone());
        Item { name: e.name, dir: e.dir, size: e.size, owner: Some(owner), mode: e.mode }
    }

    fn request(&mut self, what: &str) -> Result<String, String> {
        if self.n != WINDOW {
            return Err("this needs the desktop".into());
        }
        let what = &what.as_bytes()[..what.len().min(NAME)];
        LINKS.with(|l| {
            l[self.n].open[..what.len()].copy_from_slice(what);
            l[self.n].open_len = what.len();
        });
        tell(self.n);
        Ok(String::new())
    }

    /// Queue a job and return its result once it is over, for scripts and for
    /// other machines.
    fn run_and_wait(&mut self, args: &[String]) -> Result<String, String> {
        let line: Vec<&str> = args.iter().map(|a| a.as_str()).filter(|a| *a != "--wait").collect();
        let queued = shell::execute(&line.join(" "))?;
        let id = queued.split(' ').nth(1).and_then(|w| w.parse().ok()).ok_or("the job did not start")?;
        let started = sched::ticks();
        while sched::is_active(id) {
            if self.interrupted() {
                let _ = sched::kill(id);
                return Err("stopped".into());
            }
            // Most jobs of scripts and agents are short.
            if sched::ticks() < started + 5 { sched::nap() } else { sched::sleep(2) }
        }
        let state = sched::state(id).name();
        Ok(format!("{state}: {}\n", sched::result(id).as_str()))
    }

    /// `agents <n>` lets several ask the model at once, and measures it.
    fn agents(&mut self, args: &[String]) -> Result<String, String> {
        let Some(n) = args.get(1) else { return agents::command(args) };
        agents::measure(n.parse().map_err(|_| "usage: agents [1 to 32]")?)?;
        let mut stopped = false;
        loop {
            if let Some(done) = chat::agents_done() {
                return Ok(format!("({})\n", done.as_str()));
            }
            if self.interrupted() && !stopped {
                agents::stop_all();
                stopped = true;
            }
            sched::sleep(2);
        }
    }

    /// Stream the model's answer as it comes.
    fn ask(&mut self, question: &str) -> Result<String, String> {
        if !chat::active() && self.n != REMOTE {
            // No model here: another machine of the team may have one.
            if let Some(name) = team::brain() {
                let n = self.n;
                self.put(format!("({name} answers)\n").as_bytes());
                team::ask(&name, question, &|| STOP[n].load(Ordering::Relaxed), &mut |bytes| self.put(bytes))?;
                return Ok(String::new());
            }
        }
        chat::listen(Some(self.n));
        chat::ask(question, false)?;
        let mut at = 0;
        let mut stopped = false;
        loop {
            let mut buf = [0; 512];
            let (len, busy) = chat::answer_from(at, &mut buf);
            at += len;
            self.put(&buf[..len]);
            if !busy {
                let (count, speed, wait) = chat::last_speed();
                let note =
                    format!("({count} tokens, {}.{} per second, first after {wait} ms)", speed / 10, speed % 10);
                // Dim in the window, plain on the serial port.
                return Ok(if self.n == WINDOW { format!("\n\x1b[2m{note}\x1b[0m\n") } else { format!("\n{note}\n") });
            }
            if self.interrupted() && !stopped {
                chat::stop();
                stopped = true;
            }
            if len == 0 {
                sched::sleep(2); // or until there is more
            }
        }
    }
}

impl Os for Kernel {
    fn list(&mut self, path: &str) -> Result<Vec<Item>, String> {
        let list = storage::list(path)?;
        let names = users::owners();
        Ok(list.into_iter().map(|e| Self::item(e, &names)).collect())
    }
    fn info(&mut self, path: &str) -> Result<Item, String> {
        let e = storage::stat(path)?;
        let mut item = Self::item(e, &users::owners());
        item.name = path.rsplit('/').next().unwrap_or("").to_string();
        Ok(item)
    }
    fn chmod(&mut self, path: &str, mode: u8) -> Result<(), String> {
        storage::chmod(path, mode).map_err(text)
    }
    fn chown(&mut self, path: &str, user: &str) -> Result<(), String> {
        let uid = users::uid(user).ok_or("no such user, see: users")?;
        storage::chown(path, uid).map_err(text)
    }
    fn walk(&mut self, folder: &str) -> Option<Result<Vec<(String, Item)>, String>> {
        let names = users::owners();
        Some(storage::find(folder, |_, _| true).map_err(text).map(|all| all.into_iter().map(|(p, e)| (p, Self::item(e, &names))).collect()))
    }
    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        storage::read(path, limit).map_err(text)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        storage::write(path, data).map_err(text)
    }
    fn make_dir(&mut self, path: &str) -> Result<(), String> {
        storage::make_dir(path).map_err(text)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        storage::remove(path).map_err(text)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        storage::rename(from, to).map_err(text)
    }
    fn hold(&mut self, name: &str) -> Result<u32, String> {
        let id = storage::hold(name)?;
        sched::set_session_held(self.n, id);
        Ok(id)
    }
    fn release(&mut self) {
        sched::set_session_held(self.n, 0);
    }
    fn held(&mut self) -> Result<Vec<Held>, String> {
        let list = storage::held()?;
        Ok(list.into_iter().map(|h| Held { id: h.id, name: h.name, owner: users::name(h.owner), changes: h.changes }).collect())
    }
    fn changes(&mut self, id: u32) -> Result<Vec<Changed>, String> {
        let side = |e: Option<fs::Entry>| e.map(|e| Self::item(e, &[]));
        let list = storage::changes(id)?;
        Ok(list.into_iter().map(|c| Changed { path: format!("/{}", c.path), before: side(c.before), after: side(c.after) }).collect())
    }
    fn read_held(&mut self, id: u32, before: bool, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        storage::read_held(id, before, path, limit).map_err(text)
    }
    fn accept(&mut self, id: u32) -> Result<usize, String> {
        storage::accept(id)
    }
    fn discard(&mut self, id: u32, path: Option<&str>) -> Result<(), String> {
        storage::discard(id, path).map_err(text)
    }
    fn usage(&mut self) -> Result<(u64, u64), String> {
        storage::usage().map_err(text)
    }
    fn time(&mut self) -> u64 {
        BOOT_CLOCK.load(Ordering::Relaxed) + cpu::uptime_ms() / 1000
    }
    fn micros(&mut self) -> u64 {
        cpu::uptime_micros()
    }
    fn sleep(&mut self, ms: u64) {
        let end = sched::ticks() + ms * interrupts::TICKS_PER_SECOND as u64 / 1000;
        while sched::ticks() < end && !self.interrupted() {
            sched::sleep(end - sched::ticks());
        }
    }
    fn interrupted(&mut self) -> bool {
        STOP[self.n].load(Ordering::Relaxed)
    }
    fn put(&mut self, mut bytes: &[u8]) {
        let n = self.n;
        self.said.extend_from_slice(&bytes[bytes.len().saturating_sub(SAID)..]);
        self.said.drain(..self.said.len().saturating_sub(SAID));
        while !bytes.is_empty() {
            let done = LINKS.with(|l| {
                let link = &mut l[n];
                let room = (OUT - link.out_len).min(bytes.len());
                for (i, b) in bytes[..room].iter().enumerate() {
                    link.out[(link.out_start + link.out_len + i) % OUT] = *b;
                }
                link.out_len += room;
                room
            });
            bytes = &bytes[done..];
            tell(n);
            if !bytes.is_empty() {
                if self.interrupted() {
                    return;
                }
                sched::block_unless(|| LINKS.with(|l| l[n].out_len < OUT) || STOP[n].load(Ordering::Relaxed));
            }
        }
    }
    fn facts(&mut self) -> Facts {
        let (pool, kernel) = (memory::pool_usage(), memory::kernel_usage());
        let ticks = sched::ticks().max(1);
        Facts {
            cpu: shell::cpu_name(),
            mhz: cpu::tsc_mhz(),
            cores: smp::cores() as usize,
            vectors: if ai::simd::detect() { "AVX2" } else { "SSE" },
            pool_used: pool.used,
            pool_size: pool.size,
            kernel_used: kernel.used,
            kernel_size: kernel.size,
            jobs: sched::jobs().iter().filter(|j| j.state.active()).count(),
            load: (100 - sched::idle_ticks() * 100 / ticks) as u32,
        }
    }
    fn system(&mut self, args: &[String]) -> Option<Result<String, String>> {
        let rest = || args[1..].join(" ");
        if self.n == REMOTE && NOT_REMOTE.contains(&args[0].as_str()) {
            return Some(Err("only at the machine itself".into()));
        }
        if sched::current_held().is_some() && NOT_HELD.contains(&args[0].as_str()) {
            return Some(Err("this cannot be held, run it without try".into()));
        }
        Some(match args[0].as_str() {
            "ask" => self.ask(&rest()),
            "agents" => self.agents(args),
            "agent" => agents::command(args),
            // The shell put its folder first.
            "iron" => iron::command(self, args.get(1).map_or("/", |a| a), args.get(2..).unwrap_or(&[])),
            "team" => team::command(&args[1..], self.me() == fs::ROOT),
            "tell" => match args.get(1) {
                Some(who) if args.len() > 2 => {
                    let n = self.n;
                    team::tell(who, &args[2..].join(" "), &|| STOP[n].load(Ordering::Relaxed))
                }
                _ => Err("usage: tell <name | any | all> <command>".into()),
            },
            "run" | "app" if args.iter().any(|a| a == "--wait") => self.run_and_wait(args),
            "su" => self.su(args.get(1).map_or("root", |s| s.as_str())),
            "passwd" => self.passwd(args.get(1)),
            "useradd" => match args.get(1) {
                Some(name) => users::add(name)
                    .map(|_| format!("added {name}, home folder /home/{name}; give them a password with: passwd {name}\n"))
                    .map_err(text),
                None => Err("usage: useradd <name>".into()),
            },
            "userdel" => match args.get(1) {
                Some(name) => users::remove(name).map(|_| format!("removed {name}, /home/{name} is kept\n")).map_err(text),
                None => Err("usage: userdel <name>".into()),
            },
            "users" => Ok(users::names().join(" ") + "\n"),
            "edit" | "nano" | "vi" => match args.get(1) {
                Some(path) => self.request(&format!("edit:{path}")),
                None => self.request("app:editor"),
            },
            "open" => match args.get(1) {
                Some(app) => self.request(&format!("app:{}", app.to_ascii_lowercase())),
                None => Err("say which app, for example: open music".into()),
            },
            "theme" => match args.get(1).map(|a| a.as_str()) {
                Some(name @ ("dark" | "light" | "contrast")) => self.request(&format!("theme:{name}")),
                _ => Err("usage: theme dark|light|contrast".into()),
            },
            #[cfg(feature = "desktop")]
            "frames" => Ok(crate::desktop::frames()),
            "dmesg" => {
                let mut out = String::new();
                let mut at = 0;
                while let Some((next, line)) = console::message(at) {
                    at = next;
                    out += line.as_str();
                    out.push('\n');
                }
                Ok(out)
            }
            "lspci" => Ok(pci::describe()),
            "lsusb" => Ok(crate::usb::describe()),
            "poweroff" => shell::execute("shutdown").map_err(text),
            _ => shell::execute(&args.join(" ")).map_err(text),
        })
    }
}
