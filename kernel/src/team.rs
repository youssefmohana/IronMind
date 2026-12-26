//! This machine's place in a team of IronMind machines: it greets the others every
//! second, runs commands for them, and sends them its own. What the machines say
//! to each other is in the `team` crate.
//!
//! Off until the machine has a team key: from `team new` or `team join`, kept in
//! /etc/team, or from team.txt next to the kernel on the boot drive, for machines
//! without a disk. Commands from others run in a shell of their own, as guest.

use crate::cpu;
use crate::net::{self, Net};
use crate::sched::{self, kernel_call, Mutex};
use crate::session::{self, REMOTE};
use crate::{chat, log, memory, println, smp, storage};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};
use smoltcp::iface::SocketHandle;
use smoltcp::socket::{tcp, udp};
use smoltcp::wire::{IpAddress, Ipv4Address};
use team::{greeting, Key, Kind, Member, Members, Status, Wire, HELLO, MOST, PORT};

const FILE: &str = "/etc/team";
const GREET_MS: u64 = 1000;
/// Requests taken at once. They run one after the other.
const LINES: usize = 4;
/// A caller has this long to say what it wants.
const PATIENCE_MS: u64 = 5000;
/// Tell a waiting caller this often that its command still runs.
const ALIVE_MS: u64 = 1000;
/// Give a machine up that is silent for this long.
const SILENT_MS: u64 = 6000;
/// The most output in one message. With `all`, up to 64 machines send at once, and
/// what arrives waits in the small kernel heap of a node.
const PART: usize = 4 << 10;

struct Team {
    key: Key,
    /// As typed, for `team` to show to root.
    key_text: String,
    name: String,
    id: [u8; 6],
    members: Members,
    boot: u64,
    count: u64,
    greet_at: u64,
    /// Clock and idle ticks at the last greeting, for the load since then.
    ticks: (u64, u64),
    status: Status,
    greetings: SocketHandle,
    lines: Vec<Line>,
    /// The line whose command runs, and whether the shell is being cleaned after it.
    running: Option<usize>,
    cleaning: bool,
}

/// One request of another machine.
struct Line {
    socket: SocketHandle,
    /// For this connection alone, once its public half is sent.
    secret: Option<[u8; 32]>,
    wire: Option<Wire>,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    command: Option<Vec<u8>>,
    ended: bool,
    since: u64,
    alive_at: u64,
}

static TEAM: Mutex<Option<Team>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);

// ---- Joining

/// Join a team at boot, if this machine has a key. `given` is team.txt.
pub fn start(given: &str) {
    let kept = storage::system_read(FILE).ok().and_then(|b| String::from_utf8(b).ok());
    let text = kept.as_deref().unwrap_or(given);
    let mut lines = text.lines().map(str::trim);
    let Some(key) = lines.next().filter(|k| !k.is_empty()) else { return };
    match open(key, lines.next().filter(|n| !n.is_empty())) {
        Ok(name) => println!("team: this machine is {name}, see: team"),
        Err(e) => println!("team: {e}"),
    }
}

/// Take part with this key. Returns the machine's name.
fn open(key_text: &str, name: Option<&str>) -> Result<String, &'static str> {
    let key = Key::new(key_text)?;
    let id = net::mac().ok_or("this machine has no network card")?;
    let name = name.map_or_else(|| format!("iron-{:02x}{:02x}", id[4], id[5]), |n| n.to_string());
    if !team::valid_name(&name) {
        return Err("a name is 1 to 24 small letters, digits and -, but not any or all");
    }
    close();
    let (greetings, lines) = net::with(|n| {
        let buffer = || udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 64], vec![0; 16 << 10]);
        let mut socket = udp::Socket::new(buffer(), buffer());
        socket.bind(PORT).map_err(|_| "the team's port is taken")?;
        let greetings = n.sockets.add(socket);
        let lines = (0..LINES).map(|_| Line::new(n.sockets.add(tcp_socket(4 << 10, 16 << 10)))).collect();
        Ok((greetings, lines))
    })?;
    let team = Team {
        key,
        key_text: key_text.trim().into(),
        name: name.clone(),
        id,
        members: Members::new(),
        boot: u64::from_le_bytes(cpu::random()[..8].try_into().unwrap_or([0; 8])),
        count: 0,
        greet_at: 0,
        ticks: (0, 0),
        status: Status::default(),
        greetings,
        lines,
        running: None,
        cleaning: false,
    };
    TEAM.with(|t| *t = Some(team));
    ON.store(true, Ordering::Relaxed);
    sched::wake(sched::TEAM);
    Ok(name)
}

fn close() {
    ON.store(false, Ordering::Relaxed);
    if let Some(old) = TEAM.with(|t| t.take()) {
        if old.running.is_some() {
            session::interrupt(REMOTE);
        }
        let _ = net::with(|n| {
            n.sockets.remove(old.greetings);
            old.lines.iter().for_each(|l| {
                n.sockets.remove(l.socket);
            });
            Ok(())
        });
    }
}

pub(crate) fn tcp_socket(receive: usize, send: usize) -> tcp::Socket<'static> {
    let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; receive]), tcp::SocketBuffer::new(vec![0; send]));
    // Half a connection must not keep a line for ever.
    s.set_timeout(Some(smoltcp::time::Duration::from_secs(10)));
    s
}

// ---- The kernel task

pub extern "C" fn task() -> ! {
    loop {
        if ON.load(Ordering::Relaxed) {
            let talking = TEAM.with(|t| {
                t.as_mut().is_some_and(|t| {
                    let _ = net::with(|n| {
                        t.step(n);
                        Ok(())
                    });
                    t.running.is_some() || t.lines.iter().any(|l| l.secret.is_some())
                })
            });
            if talking { sched::nap() } else { sched::sleep(1) }
        } else {
            sched::block_unless(|| ON.load(Ordering::Relaxed));
        }
    }
}

impl Team {
    fn step(&mut self, n: &mut Net) {
        n.poll();
        let now = cpu::uptime_ms();
        self.listen(n, now);
        if now >= self.greet_at {
            self.greet_at = now + GREET_MS;
            for name in self.members.forget(now) {
                log!("[team] {name} is gone");
            }
            self.greet(n);
        }
        for i in 0..self.lines.len() {
            if self.lines[i].step(n, &self.key, now).is_err() {
                if self.running == Some(i) && !self.cleaning {
                    // Whoever asked is gone.
                    session::interrupt(REMOTE);
                    self.running = Some(usize::MAX);
                }
                self.lines[i] = Line::new(self.lines[i].socket);
            }
        }
        self.work(now);
        self.lines.iter_mut().for_each(|l| l.flush(n));
        n.poll();
    }

    fn listen(&mut self, n: &mut Net, now: u64) {
        let mut packet = [0; 512];
        while let Ok((len, from)) = n.sockets.get_mut::<udp::Socket>(self.greetings).recv_slice(&mut packet) {
            let IpAddress::Ipv4(ip) = from.endpoint.addr;
            if n.iface.ipv4_addr().is_none() {
                // Nobody is here before this machine has an address to answer from.
                continue;
            }
            if let Some(name) = self.members.hear(&self.key, self.id, &packet[..len], ip.octets(), now) {
                log!("[team] {name} is here");
            }
            // Its hardware address is its signed id, so a call need not ask for it first.
            if let Some(m) = self.members.all().iter().find(|m| m.ip == ip.octets()) {
                n.learn(ip, m.id);
            }
        }
    }

    fn greet(&mut self, n: &mut Net) {
        let (ticks, idle) = (sched::ticks(), sched::idle_ticks());
        let (past, rest) = (ticks - self.ticks.0, idle.saturating_sub(self.ticks.1));
        self.ticks = (ticks, idle);
        let pool = memory::pool_usage();
        self.status = Status {
            name: self.name.clone(),
            cores: smp::cores() as u16,
            load: (100 - (rest * 100 / past.max(1)).min(100)) as u8,
            busy: self.running.is_some(),
            jobs: sched::jobs().iter().filter(|j| j.state.active()).count() as u16,
            free_mb: ((pool.size - pool.used) >> 20) as u32,
            total_mb: (pool.size >> 20) as u32,
            model: chat::ready_model(),
        };
        self.count += 1;
        let bytes = greeting(&self.key, self.id, self.boot, self.count, &self.status);
        if n.iface.ipv4_addr().is_some() {
            let _ = n.sockets.get_mut::<udp::Socket>(self.greetings).send_slice(&bytes, (Ipv4Address::BROADCAST, PORT));
        }
    }

    /// Keep the shell for the others going: one command at a time, first come first
    /// served.
    fn work(&mut self, now: u64) {
        let Some(i) = self.running else {
            let waiting = |l: &&(usize, u64)| l.1 != u64::MAX;
            let asked: Vec<(usize, u64)> =
                self.lines.iter().enumerate().map(|(i, l)| (i, if l.command.is_some() { l.since } else { u64::MAX })).collect();
            if let Some(&(i, _)) = asked.iter().filter(waiting).min_by_key(|l| l.1) {
                let command = self.lines[i].command.take().unwrap_or_default();
                let sent = session::send(REMOTE, &String::from_utf8_lossy(&command), 100);
                match sent {
                    Ok(()) => (self.running, self.cleaning) = (Some(i), false),
                    Err(e) => self.lines[i].end(e.as_bytes()),
                }
            }
            return;
        };
        // Wait for the caller to take what there is before more is read.
        if self.lines.get(i).is_some_and(|l| l.outbox.len() > MOST) {
            return;
        }
        let mut out = Vec::new();
        let state = session::take(REMOTE, &mut out);
        if let Some(line) = self.lines.get_mut(i).filter(|_| !self.cleaning) {
            line.show(&out, now);
        }
        if state.secret {
            session::interrupt(REMOTE); // nobody can type a password there
        }
        if state.running {
            return;
        }
        if self.cleaning {
            self.running = None;
            return;
        }
        if let Some(line) = self.lines.get_mut(i) {
            line.end(b"");
        }
        // Leave nothing of this caller for the next: no folder, no variables.
        if state.more {
            session::interrupt(REMOTE);
        }
        self.cleaning = session::send(REMOTE, "exit", 100).is_ok();
        if !self.cleaning {
            self.running = None;
        }
    }
}

impl Line {
    fn new(socket: SocketHandle) -> Self {
        Line { socket, secret: None, wire: None, inbox: Vec::new(), outbox: Vec::new(), command: None, ended: false, since: 0, alive_at: 0 }
    }

    /// Take what came in. Fails when the line is to be used for the next caller.
    fn step(&mut self, n: &mut Net, key: &Key, now: u64) -> Result<(), ()> {
        let s = n.sockets.get_mut::<tcp::Socket>(self.socket);
        if !s.is_open() {
            if self.secret.is_some() {
                return Err(());
            }
            let _ = s.listen(PORT);
            return Ok(());
        }
        let Some(secret) = self.secret else {
            if s.may_send() {
                let secret = cpu::random();
                self.outbox.extend_from_slice(&seal::public(&secret));
                (self.secret, self.since) = (Some(secret), now);
            }
            return Ok(());
        };
        let asked = self.wire.is_some() && self.alive_at > 0;
        if !s.may_recv() || !asked && now > self.since + PATIENCE_MS || self.ended && now > self.since + PATIENCE_MS {
            s.abort();
            return Err(());
        }
        if asked {
            return Ok(());
        }
        while s.can_recv() && self.inbox.len() < 2 * MOST {
            let _ = s.recv(|b| (b.len(), self.inbox.extend_from_slice(b)));
        }
        if self.wire.is_none() && self.inbox.len() >= HELLO {
            let caller: [u8; HELLO] = core::array::from_fn(|i| self.inbox[i]);
            self.inbox.drain(..HELLO);
            self.wire = Some(Wire::new(key, &secret, &caller, false).map_err(|_| s.abort())?);
        }
        if let Some(w) = &mut self.wire {
            match w.open(&mut self.inbox) {
                Ok(Some((Kind::Run, command))) => {
                    (self.command, self.alive_at) = (Some(command), now + ALIVE_MS);
                }
                Ok(None) => {}
                _ => {
                    log!("[team] refused a machine that does not have this team's key");
                    s.abort();
                    return Err(());
                }
            }
        }
        Ok(())
    }

    fn show(&mut self, out: &[u8], now: u64) {
        let Some(w) = &mut self.wire else { return };
        for part in out.chunks(PART) {
            w.seal(Kind::Out, part, &mut self.outbox);
        }
        if !out.is_empty() {
            self.alive_at = now + ALIVE_MS;
        }
    }

    fn end(&mut self, text: &[u8]) {
        if let Some(w) = &mut self.wire {
            w.seal(Kind::End, text, &mut self.outbox);
        }
        (self.ended, self.since) = (true, cpu::uptime_ms());
    }

    fn flush(&mut self, n: &mut Net) {
        let now = cpu::uptime_ms();
        if self.alive_at > 0 && now >= self.alive_at && !self.ended {
            self.alive_at = now + ALIVE_MS;
            if let Some(w) = &mut self.wire {
                w.seal(Kind::Alive, b"", &mut self.outbox);
            }
        }
        send_some(n, self.socket, &mut self.outbox);
    }
}

pub(crate) fn send_some(n: &mut Net, socket: SocketHandle, outbox: &mut Vec<u8>) {
    let s = n.sockets.get_mut::<tcp::Socket>(socket);
    if !outbox.is_empty() && s.can_send() {
        let sent = s.send_slice(outbox).unwrap_or(0);
        outbox.drain(..sent);
    }
}

// ---- Asking the others

/// A command that runs on another machine.
struct Call {
    name: String,
    key: Key,
    socket: SocketHandle,
    command: Vec<u8>,
    wire: Option<Wire>,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    heard: u64,
    done: Option<Result<(), &'static str>>,
}

impl Call {
    fn start(n: &mut Net, m: &Member, key: &Key, command: &str) -> Self {
        let socket = n.sockets.add(tcp_socket(8 << 10, 2 << 10));
        let port = net::local_port();
        let cx = n.iface.context();
        let to = (Ipv4Address::from(m.ip), PORT);
        let connected = n.sockets.get_mut::<tcp::Socket>(socket).connect(cx, to, port);
        Call {
            name: m.status.name.clone(),
            key: key.clone(),
            socket,
            command: command.into(),
            wire: None,
            inbox: Vec::new(),
            outbox: Vec::new(),
            heard: cpu::uptime_ms(),
            done: connected.is_err().then_some(Err("could not connect")),
        }
    }

    /// Go on with the call. Returns new output.
    fn step(&mut self, n: &mut Net) -> Vec<u8> {
        let mut out = Vec::new();
        if self.done.is_none() {
            self.done = self.exchange(n, &mut out).transpose();
            if self.done.is_some() {
                n.sockets.get_mut::<tcp::Socket>(self.socket).abort();
            }
        }
        out
    }

    fn exchange(&mut self, n: &mut Net, out: &mut Vec<u8>) -> Result<Option<()>, &'static str> {
        let now = cpu::uptime_ms();
        let s = n.sockets.get_mut::<tcp::Socket>(self.socket);
        while s.can_recv() && self.inbox.len() < 4 * MOST {
            let _ = s.recv(|b| (b.len(), self.inbox.extend_from_slice(b)));
            self.heard = now;
        }
        let open = s.is_active();
        if self.wire.is_none() && self.inbox.len() >= HELLO {
            let called: [u8; HELLO] = core::array::from_fn(|i| self.inbox[i]);
            self.inbox.drain(..HELLO);
            let secret = cpu::random();
            let mut w = Wire::new(&self.key, &secret, &called, true)?;
            self.outbox.extend_from_slice(&seal::public(&secret));
            w.seal(Kind::Run, &self.command, &mut self.outbox);
            self.wire = Some(w);
        }
        if let Some(w) = &mut self.wire {
            while let Some((kind, text)) = w.open(&mut self.inbox)? {
                match kind {
                    Kind::Out => out.extend_from_slice(&text),
                    Kind::End => {
                        out.extend_from_slice(&text);
                        return Ok(Some(()));
                    }
                    _ => {}
                }
            }
        }
        if !open {
            return Err("it is busy with others, or refused the call");
        }
        if now > self.heard + SILENT_MS {
            return Err("it does not answer");
        }
        send_some(n, self.socket, &mut self.outbox);
        Ok(None)
    }
}

/// Run `command` on the machines that `who` means, all at the same time. `show`
/// gets the number of the machine and its output as it comes. Returns the names of
/// the machines and how it went there.
fn call(who: &str, command: &str, stop: &dyn Fn() -> bool, show: &mut dyn FnMut(usize, &[u8])) -> Result<Vec<(String, Result<(), &'static str>)>, &'static str> {
    if command.len() > MOST {
        return Err("the command is too long");
    }
    let mut calls = kernel_call(|| {
        let (to, key) = TEAM.with(|t| {
            let t = t.as_mut().ok_or("this machine is not in a team, see: help team")?;
            Ok::<_, &'static str>((t.members.choose(who)?, t.key.clone()))
        })?;
        net::with(|n| Ok(to.iter().map(|m| Call::start(n, m, &key, command)).collect::<Vec<_>>()))
    })?;
    let mut stopped = false;
    let result = loop {
        // Memory that calls keep comes from the kernel, not from the shell's own.
        let news = kernel_call(|| {
            net::with(|n| {
                n.poll();
                let news: Vec<Vec<u8>> = calls.iter_mut().map(|c| c.step(n)).collect();
                n.poll();
                Ok(news)
            })
        });
        let news = match news {
            Ok(news) => news,
            Err(e) => break Err(e),
        };
        let quiet = news.iter().all(|b| b.is_empty());
        news.iter().enumerate().filter(|(_, b)| !b.is_empty()).for_each(|(i, b)| show(i, b));
        if calls.iter().all(|c| c.done.is_some()) {
            break Ok(());
        }
        if stop() {
            stopped = true;
            break Ok(());
        }
        if quiet {
            sched::nap();
        }
    };
    let names = calls.iter().map(|c| (c.name.clone(), c.done.unwrap_or(Err("stopped")))).collect();
    kernel_call(|| {
        let _ = net::with(|n| {
            calls.iter().for_each(|c| n.sockets.get_mut::<tcp::Socket>(c.socket).abort());
            n.poll();
            calls.iter().for_each(|c| {
                n.sockets.remove(c.socket);
            });
            Ok(())
        });
        drop(calls);
    });
    result?;
    if stopped { Err("stopped") } else { Ok(names) }
}

/// `tell <name | any | all> <command>`: the output, for pipes and variables. With
/// `all`, each line begins with the machine's name.
pub fn tell(who: &str, command: &str, stop: &dyn Fn() -> bool) -> Result<String, String> {
    // It is in memory up to three times on its way through the shell.
    let most = memory::session_size() / 6;
    let too_much = || format!("more than {} KB of output, let the machines send less, as with: | tail", most >> 10);
    let mut outs: Vec<Vec<u8>> = Vec::new();
    let (size, full) = (Cell::new(0), Cell::new(false));
    let went = call(who, command, &|| stop() || full.get(), &mut |i, bytes| {
        size.set(size.get() + bytes.len());
        if size.get() > most {
            return full.set(true);
        }
        if outs.len() <= i {
            outs.resize(i + 1, Vec::new());
        }
        outs[i].extend_from_slice(bytes);
    });
    if full.get() {
        return Err(too_much());
    }
    let done = went?;
    outs.resize(done.len(), Vec::new());
    let lines = |out: &[u8]| out.iter().filter(|b| **b == b'\n').count() + 1;
    let names: usize = if who == "all" { done.iter().zip(&outs).map(|(d, o)| lines(o) * (d.0.len() + 2)).sum() } else { 0 };
    if size.get() + names > 2 * most {
        return Err(too_much());
    }
    let mut text = String::with_capacity(size.get() + names);
    for ((name, went), out) in done.iter().zip(&outs) {
        let out = String::from_utf8_lossy(out);
        if who == "all" {
            out.lines().for_each(|l| {
                let _ = writeln!(text, "{name}: {l}");
            });
            if let Err(e) = went {
                let _ = writeln!(text, "{name}: ({e})");
            }
        } else {
            text += &out;
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            if let Err(e) = went {
                return Err(if text.is_empty() { format!("{name}: {e}") } else { format!("{name}: {e}, after:\n{text}") });
            }
        }
    }
    Ok(text)
}

/// This machine's name in its team.
pub fn name() -> Option<String> {
    kernel_call(|| TEAM.with(|t| t.as_ref().map(|t| t.name.clone())))
}

/// The name of a machine that can answer questions.
pub fn brain() -> Option<String> {
    kernel_call(|| TEAM.with(|t| t.as_ref().and_then(|t| t.members.brain().map(|m| m.status.name.clone()))))
}

/// Ask the model of the machine `name`, showing the answer as it comes.
pub fn ask(name: &str, question: &str, stop: &dyn Fn() -> bool, show: &mut dyn FnMut(&[u8])) -> Result<(), String> {
    // In quotes, so that the shell there takes it as it is.
    let command = format!("ask '{}'", question.replace('\'', "'\\''"));
    let done = call(name, &command, stop, &mut |_, bytes| show(bytes))?;
    done.into_iter().try_for_each(|(name, went)| went.map_err(|e| format!("{name}: {e}")))
}

// ---- The team command

fn save(key: &str, name: &str) -> &'static str {
    match storage::system_write(FILE, format!("{key}\n{name}\n").as_bytes()) {
        Ok(()) => "",
        Err(_) => "without a disk, this lasts until the machine is switched off\n",
    }
}

/// `team [new | join <key> | name <name> | key | leave]`
pub fn command(args: &[String], root: bool) -> Result<String, String> {
    let arg = |i: usize| args.get(i).map(|s| s.as_str());
    if arg(0).is_some() && !root {
        return Err("only root changes the team".into());
    }
    kernel_call(|| {
        let current = TEAM.with(|t| t.as_ref().map(|t| (t.key_text.clone(), t.name.clone())));
        let kept = |key: &str, name: Option<&str>| -> Result<(String, &'static str), String> {
            let name = open(key, name)?;
            let note = save(key, &name);
            Ok((name, note))
        };
        match arg(0) {
            None => list(),
            Some("new") => {
                let key: String = cpu::random()[..16].iter().map(|b| format!("{b:02x}")).collect();
                let (name, note) = kept(&key, None)?;
                Ok(format!("a new team, and this machine is {name}. On each other machine:\n  team join {key}\nWhoever has this key can run commands on the team's machines, as guest.\n{note}"))
            }
            Some("join") => {
                let (name, note) = kept(arg(1).ok_or("usage: team join <key>")?, arg(2))?;
                Ok(format!("in the team as {name}\n{note}"))
            }
            Some("name") => {
                let (key, _) = current.ok_or("this machine is not in a team")?;
                let (name, note) = kept(&key, Some(arg(1).ok_or("usage: team name <name>")?))?;
                Ok(format!("this machine is now {name}\n{note}"))
            }
            Some("key") => Ok(current.ok_or("this machine is not in a team")?.0 + "\n"),
            Some("leave") => {
                close();
                // Empty rather than gone, so that team.txt does not bring it back.
                let _ = storage::system_write(FILE, b"\n");
                Ok("left the team\n".into())
            }
            Some(_) => Err("usage: team [new | join <key> [name] | name <name> | key | leave]".into()),
        }
    })
}

/// This machine first, then the others.
pub fn machines() -> Vec<(Status, Option<Ipv4Address>)> {
    TEAM.with(|t| {
        let Some(t) = t else { return Vec::new() };
        let others = t.members.all().iter().map(|m| (m.status.clone(), Some(Ipv4Address::from(m.ip))));
        core::iter::once((t.status.clone(), None)).chain(others).collect()
    })
}

fn list() -> Result<String, String> {
    let all = machines();
    if all.is_empty() {
        return Err("this machine is not in a team. Start one with: team new".into());
    }
    let mut out = format!("{:<24} {:<16} {:>5} {:>5} {:>5} {:>14}  {}\n", "NAME", "ADDRESS", "CORES", "LOAD", "JOBS", "FREE MEMORY", "MODEL");
    for (s, ip) in &all {
        let ip = ip.map_or_else(|| "this machine".to_string(), |ip| ip.to_string());
        let memory = format!("{} of {} MB", s.free_mb, s.total_mb);
        let _ = writeln!(out, "{:<24} {ip:<16} {:>5} {:>4}% {:>5} {memory:>14}  {}", s.name, s.cores, s.load, s.jobs, s.model);
    }
    Ok(out)
}
