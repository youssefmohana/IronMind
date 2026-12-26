//! Building projects on another computer that has the compilers (`host/`, the program
//! `iron-host`): send what changed, show what the compiler says, bring back the result.

use crate::cpu::{self, Global};
use crate::net::{self, Net};
use crate::team::{send_some, tcp_socket};
use crate::sched::{self, kernel_call};
use crate::storage;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp;
use team::files::{give, take, Listed, Peer, Store, BUILD_PORT, LARGEST, MOST_FILES};
use team::{Key, Kind, Wire, HELLO};
use ui::BuildRow;

/// "address[:port] key". Only root sets it; anyone here may build there.
const HOST: &str = "/etc/iron-host";
const SILENT_MS: u64 = 15_000;
/// The end of the output that is searched for problems.
const KEEP: usize = 256 << 10;
/// The error after Ctrl+C.
pub const STOPPED: &str = "stopped";
const ROWS: usize = 12;
const TIMES: usize = 20;

static BOARD: Global<Vec<BuildRow>> = Global::new(Vec::new());
/// Checksums of files that were read already, by path.
static SUMS: Global<BTreeMap<String, (fs::Version, [u8; 32])>> = Global::new(BTreeMap::new());

pub fn board() -> Vec<BuildRow> {
    BOARD.with(|b| b.clone())
}

// ---- The machine

pub fn host() -> Result<(String, String), &'static str> {
    let none = "no build machine is known; start iron-host on a PC, then: iron host add <address> <key>";
    let text = storage::system_read(HOST).ok().and_then(|b| String::from_utf8(b).ok()).ok_or(none)?;
    let (address, key) = text.trim().split_once(' ').ok_or(none)?;
    Ok((address.into(), key.into()))
}

pub fn set_host(new: Option<(&str, &str)>) -> Result<(), &'static str> {
    let text = match new {
        Some((address, key)) => {
            Key::new(key)?;
            place(address)?;
            format!("{address} {key}\n")
        }
        None => String::new(),
    };
    storage::system_write(HOST, text.as_bytes())
}

fn place(address: &str) -> Result<(&str, u16), &'static str> {
    match address.rsplit_once(':') {
        Some((h, p)) => Ok((h, p.parse().map_err(|_| "the port is not a number")?)),
        None => Ok((address, BUILD_PORT)),
    }
}

/// A connection to it. All its calls wait, and end when `stop` says so.
struct Line<'a> {
    socket: SocketHandle,
    wire: Option<Wire>,
    key: Key,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    heard: u64,
    os: &'a mut dyn sh::Os,
    /// Says that the work became useless.
    stale: &'a mut dyn FnMut() -> bool,
}

impl<'a> Line<'a> {
    fn connect(os: &'a mut dyn sh::Os, stale: &'a mut dyn FnMut() -> bool) -> Result<Self, &'static str> {
        let (address, key) = host()?;
        let (name, port) = place(&address)?;
        net::wait(net::configured)?;
        let ip = net::resolve(name)?;
        let socket = net::with(|n| {
            let socket = n.sockets.add(tcp_socket(256 << 10, 128 << 10));
            let cx = n.iface.context();
            let connected = n.sockets.get_mut::<tcp::Socket>(socket).connect(cx, (ip, port), net::local_port());
            if connected.is_err() {
                n.sockets.remove(socket);
                return Err("could not connect");
            }
            Ok(socket)
        })?;
        Ok(Line { socket, wire: None, key: Key::new(&key)?, inbox: Vec::new(), outbox: Vec::new(), heard: cpu::uptime_ms(), os, stale })
    }

    /// Move bytes both ways.
    fn step(&mut self) -> Result<(), &'static str> {
        if self.os.interrupted() || (self.stale)() {
            return Err(STOPPED);
        }
        let now = cpu::uptime_ms();
        let open = net::with(|n: &mut Net| {
            n.poll();
            let s = n.sockets.get_mut::<tcp::Socket>(self.socket);
            while s.can_recv() && self.inbox.len() < 1 << 20 {
                let _ = s.recv(|b| (b.len(), self.inbox.extend_from_slice(b)));
                self.heard = now;
            }
            let open = s.is_active();
            if !self.outbox.is_empty() {
                send_some(n, self.socket, &mut self.outbox);
                n.poll();
            }
            Ok(open)
        })?;
        if !open && self.inbox.is_empty() {
            return Err("the build machine is not there, or ended the connection");
        }
        if now > self.heard + SILENT_MS {
            return Err("the build machine does not answer");
        }
        Ok(())
    }

    fn wire(&mut self) -> Result<&mut Wire, &'static str> {
        while self.wire.is_none() {
            self.step()?;
            if self.inbox.len() >= HELLO {
                let theirs: [u8; HELLO] = core::array::from_fn(|i| self.inbox[i]);
                self.inbox.drain(..HELLO);
                let secret = cpu::random();
                self.outbox.extend_from_slice(&seal::public(&secret));
                self.wire = Some(Wire::new(&self.key, &secret, &theirs, true)?);
            } else {
                sched::nap();
            }
        }
        self.wire.as_mut().ok_or("not connected")
    }
}

impl Peer for Line<'_> {
    fn send(&mut self, kind: Kind, text: &[u8]) -> Result<(), String> {
        let mut out = core::mem::take(&mut self.outbox);
        self.wire()?.seal(kind, text, &mut out);
        // What the greeting left to send comes first.
        self.outbox.append(&mut out);
        while self.outbox.len() > 64 << 10 {
            self.step()?;
            sched::nap();
        }
        Ok(())
    }
    fn receive(&mut self) -> Result<(Kind, Vec<u8>), String> {
        self.wire()?;
        loop {
            if let Some(w) = &mut self.wire {
                if let Some(m) = w.open(&mut self.inbox)? {
                    return Ok(m);
                }
            }
            let before = self.inbox.len();
            self.step()?;
            if self.inbox.len() == before {
                sched::nap();
            }
        }
    }
}

impl Drop for Line<'_> {
    fn drop(&mut self) {
        let _ = net::with(|n| {
            n.sockets.get_mut::<tcp::Socket>(self.socket).abort();
            n.poll();
            n.sockets.remove(self.socket);
            Ok(())
        });
    }
}

// ---- The project

/// A project's folder, or the part of it that goes one way.
struct Folder<'a> {
    root: &'a str,
    wanted: fn(&str) -> bool,
}

/// What a project is made of, and not what was built from it.
fn sources(path: &str) -> bool {
    !path.starts_with("build/") && !path.split('/').any(|p| matches!(p, ".git" | "target" | "node_modules"))
}

/// Programs that a build machine sent. The same places as in `host/src/main.rs`.
fn results(path: &str) -> bool {
    let program = path.ends_with(".wasm") || path.ends_with(".exe");
    program && (path.starts_with("build/") || path.starts_with("target/") && path.contains("release/"))
}

impl Folder<'_> {
    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }

    fn all(&self) -> Result<Vec<(String, u64)>, &'static str> {
        let start = self.root.len() + 1;
        let all = storage::find(self.root, |_, _| true)?;
        let inside = all.into_iter().filter(|(_, e)| !e.dir && e.size <= LARGEST).filter_map(|(p, e)| Some((p.get(start..)?.to_string(), e.size)));
        Ok(inside.filter(|(p, _)| (self.wanted)(p)).collect())
    }
}

impl Store for Folder<'_> {
    fn list(&mut self) -> Result<Vec<Listed>, String> {
        let mut out = Vec::new();
        for (path, size) in self.all()? {
            let full = self.at(&path);
            let version = storage::version(&full)?;
            let known = SUMS.with(|s| s.get(&full).filter(|k| k.0 == version).map(|k| k.1));
            let sum = match known {
                Some(sum) => sum,
                None => {
                    let mut sum = sh::Sha256::new();
                    sum.add(&storage::read(&full, LARGEST as usize)?);
                    let sum = sum.digest();
                    // Kernel memory: a shell's own is emptied when it starts again.
                    let full = full.as_str();
                    kernel_call(|| SUMS.with(|s| {
                        if s.len() >= MOST_FILES {
                            s.clear();
                        }
                        s.insert(full.into(), (version, sum));
                    }));
                    sum
                }
            };
            out.push(Listed { path, size, sum });
        }
        Ok(out)
    }
    fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
        Ok(storage::read(&self.at(path), LARGEST as usize)?)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        for (i, _) in path.match_indices('/') {
            let folder = self.at(&path[..i]);
            if storage::is_dir(&folder) != Ok(true) {
                storage::make_dir(&folder)?;
            }
        }
        Ok(storage::write(&self.at(path), data)?)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        Ok(storage::remove(&self.at(path))?)
    }
}

/// The project around a folder: where the file is that says how to build it.
pub fn project(folder: &str) -> String {
    let mut at = folder.trim_end_matches('/');
    while !at.is_empty() {
        if ["iron.toml", "Cargo.toml", "package.json", "Makefile"].iter().any(|f| storage::stat(&format!("{at}/{f}")).is_ok()) {
            return at.into();
        }
        at = at.rsplit_once('/').map_or("", |(p, _)| p);
    }
    folder.trim_end_matches('/').into()
}

/// Changes when any of the project's own files do.
pub fn state(root: &str) -> u64 {
    let list = Folder { root, wanted: sources }.all().unwrap_or_default();
    // FNV-1a over names and versions.
    let mut sum = 0xcbf2_9ce4_8422_2325u64;
    for (path, _) in list {
        let version = storage::version(&format!("{root}/{path}")).ok();
        for b in path.bytes().chain(format!("{version:?}").bytes()) {
            sum = (sum ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    sum
}

/// Programs that the last builds left.
pub fn programs(root: &str) -> Vec<String> {
    Folder { root, wanted: results }.all().unwrap_or_default().into_iter().map(|(p, _)| p).collect()
}

/// Its name on the build machine. Two projects of the same name do not share a folder.
fn name(root: &str) -> String {
    let sum = root.bytes().fold(5381u32, |s, b| s.wrapping_mul(33) ^ b as u32);
    let base: String = root.rsplit('/').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric()).take(24).collect();
    format!("p{sum:08x}{base}")
}

/// What came of it, and the end of what was said.
pub struct Outcome {
    pub ok: bool,
    pub said: String,
}

/// Do `what` ("build", "test" or "git") with the project on the build machine.
pub fn make(root: &str, what: &'static str, args: &[String], os: &mut dyn sh::Os, stale: &mut dyn FnMut() -> bool) -> Result<Outcome, String> {
    if root.is_empty() {
        return Err("a project needs a folder of its own".into());
    }
    let git = what == "git";
    let clone = git && args.first().is_some_and(|a| a == "clone");
    let start = cpu::uptime_ms();
    if !git {
        begin(root, what);
    }
    let result = (|| {
        let mut line = Line::connect(os, stale)?;
        let order = [what, &name(root)].into_iter().chain(args.iter().map(|a| a.as_str())).collect::<Vec<_>>().join("\n");
        line.send(Kind::Run, order.as_bytes())?;
        let all: fn(&str) -> bool = if git { |p| !p.starts_with("target/") } else { sources };
        if !clone {
            give(&mut line, &mut Folder { root, wanted: all })?;
        }
        let mut said = Vec::new();
        // The first part of the results ends the output, so it is put back for `take`.
        let mut line = loop {
            match line.receive()? {
                (Kind::Out, text) => {
                    line.os.put(&text);
                    if said.len() + text.len() > KEEP {
                        said.drain(..(said.len() + text.len() - KEEP).min(said.len()));
                    }
                    said.extend_from_slice(&text);
                }
                (Kind::End, text) => return Err(String::from_utf8_lossy(&text).into_owned()),
                (Kind::File, text) => break Again { line, first: Some((Kind::File, text)) },
                _ => {}
            }
        };
        // With Git, what is gone there goes here too.
        let keep: fn(&str) -> bool = if git { all } else { results };
        take(&mut line, &mut Folder { root, wanted: keep }, git)?;
        loop {
            if let (Kind::End, how) = line.receive()? {
                return Ok(Outcome { ok: how == b"ok", said: String::from_utf8_lossy(&said).into_owned() });
            }
        }
    })();
    if !git {
        end(root, &result, (cpu::uptime_ms() - start) as u32);
    }
    result
}

struct Again<'a> {
    line: Line<'a>,
    first: Option<(Kind, Vec<u8>)>,
}

impl Peer for Again<'_> {
    fn send(&mut self, kind: Kind, text: &[u8]) -> Result<(), String> {
        self.line.send(kind, text)
    }
    fn receive(&mut self) -> Result<(Kind, Vec<u8>), String> {
        self.first.take().map_or_else(|| self.line.receive(), Ok)
    }
}

// ---- The Build Board

fn begin(root: &str, what: &'static str) {
    // The board outlives the shell that builds.
    kernel_call(|| BOARD.with(|b| {
        let mut row = BuildRow { project: root.into(), ..BuildRow::default() };
        if let Some(i) = b.iter().position(|r| r.project == root) {
            row = b.remove(i);
        }
        (row.what, row.running) = (what, true);
        b.insert(0, row);
        b.drain(ROWS.min(b.len())..);
    }));
}

fn end(root: &str, result: &Result<Outcome, String>, ms: u32) {
    kernel_call(|| BOARD.with(|b| {
        let Some(row) = b.iter_mut().find(|r| r.project == root) else { return };
        row.running = false;
        // One that was stopped says nothing about the project.
        let Ok(done) = result else { return };
        row.ok = Some(done.ok);
        let first = if done.ok { None } else { sh::problems(&done.said).into_iter().next() };
        row.problem = first.map(|p| (format!("{root}/{}", p.file), p.line, p.text));
        row.times.push(ms);
        let old = row.times.len().saturating_sub(TIMES);
        row.times.drain(..old);
    }));
}
