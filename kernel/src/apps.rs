//! Apps: WebAssembly programs (the `wasm` crate) run as jobs. An app's memory,
//! the interpreter's included, comes out of its job's budget, `kill` stops it at
//! any instruction, and what it prints goes to the system messages.
//!
//! An app without an `app.toml` gets a clock, random numbers and output. One with it
//! also has a folder of its own, and may ask its user for more, see `guests::permit`.
//! What it writes to the user's folders waits for a yes (held changes), unless the
//! user said that it may write there at once.

use crate::cpu::{self, Global};
use crate::sched::{self, Text};
use crate::{agents, guests, jobs, log, net, storage, users};
use ai::admit::Priority;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use wasm::{Fault, Item, Manifest, Right};

pub const FOLDER: &str = "/apps";
/// Next to the apps, each folder of an app and a user: `<uid>-<app>`.
const DATA: &str = "/apps/data";
/// Folders in `/apps` that are no apps.
pub const RESERVED: [&str; 5] = ["allowed", "data", "cache", "sources", "hello"];
/// An argument of the system, not of the program: let it change files at once.
pub const DIRECT: &str = "--direct";
/// The most an app may keep in its own folder.
const MAX_DATA: u64 = 64 << 20;
/// The most it may fetch at once.
const MAX_GET: usize = 8 << 20;
/// Apps waiting to start or running: (job, command line).
/// One per job that may run at once. Sized at boot, see `init`.
static LINES: Global<Vec<(u32, Text)>> = Global::new(Vec::new());
/// Held while an app is started.
static STARTING: Global<()> = Global::new(());

pub fn init(jobs: usize) {
    let lines = alloc::vec![(0, Text::EMPTY); jobs];
    LINES.with(|l| *l = lines);
}

/// A small app that comes with the system.
const HELLO: &[u8] = include_bytes!("../../wasm/apps/hello.wasm");

/// Start `line` ("<file> [args]") as a job with `mem` bytes. Returns the job.
pub fn start(line: &str, mem: usize, cpu_limit: u32) -> Result<u32, &'static str> {
    let text = Text::new(format_args!("{line}"));
    if text.as_str() != line {
        return Err("the command line is too long or has special characters");
    }
    // Nothing may come between finding a free slot and filling it.
    STARTING.with(|()| {
        let free = LINES.with(|l| l.iter().position(|(job, _)| *job == 0 || !sched::is_active(*job)));
        let slot = free.ok_or("too many apps are running")?;
        let id = sched::submit(jobs::Kind::App, Priority::Normal, mem, cpu_limit)?;
        LINES.with(|l| l[slot] = (id, text));
        Ok(id)
    })
}

struct Output {
    id: u32,
    line: Vec<u8>,
    /// What rights are kept under: the name of a package, or the folder of another app.
    app: String,
    manifest: Option<Manifest>,
    /// (what the app calls it, its path) of all folders it may use.
    folders: Vec<(String, String)>,
    /// Those of them that it changes at once. The first one is its own.
    live: Vec<String>,
    /// Bytes in its own folder.
    kept: u64,
    /// Addresses it may talk to, or not, and whether it may ask the model.
    decided: Vec<(Right, String, bool)>,
}

fn fault(e: &'static str) -> Fault {
    use fs::Error;
    let known = [
        (Error::NotFound, Fault::NotFound),
        (Error::Denied, Fault::Denied),
        (Error::Exists, Fault::Exists),
        (Error::NoSpace, Fault::Full),
        (Error::NotEmpty, Fault::NotEmpty),
        (Error::TooLarge, Fault::TooLarge),
    ];
    known.iter().find(|(k, _)| k.message() == e).map_or(Fault::Broken, |(_, f)| *f)
}

/// Whether `path` is `folder` or in it.
fn within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder.trim_end_matches('/')).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

impl Output {
    fn flush(&mut self) {
        let text = core::str::from_utf8(&self.line).unwrap_or("(not text)");
        log!("[app {}] {text}", self.id);
        self.line.clear();
    }

    /// Work on a file: on the live ones where the app may do that, else on held changes.
    fn on<R>(&self, path: &str, f: impl FnOnce() -> Result<R, &'static str>) -> Result<R, Fault> {
        let result = if self.live.iter().any(|l| within(path, l)) { sched::directly(f) } else { f() };
        result.map_err(fault)
    }

    /// Before it changes `path`. The apps and what they were allowed are not for apps.
    fn may_change(&self, path: &str) -> Result<(), Fault> {
        let own = self.live.first().is_some_and(|own| within(path, own));
        if own || !within(path, FOLDER) { Ok(()) } else { Err(Fault::Denied) }
    }

    /// Ask once, then remember for as long as the app runs.
    fn permit(&mut self, right: Right, on: &str) -> Result<(), Fault> {
        if let Some(d) = self.decided.iter().find(|d| d.0 == right && d.1 == on) {
            return if d.2 { Ok(()) } else { Err(Fault::Denied) };
        }
        let wants = |m: &Manifest| m.wants.iter().any(|(r, o)| *r == right && o == on);
        let yes = match &self.manifest {
            Some(m) if wants(m) => guests::permit(self.id, &self.app, right, on, m.reason(right)),
            _ => false,
        };
        guests::decided(self.id, right, on, yes);
        self.decided.push((right, on.into(), yes));
        if yes { Ok(()) } else { Err(Fault::Denied) }
    }

    /// Give it its folders, asking its user where the manifest wants one of theirs.
    fn open(&mut self, name: &str) -> Result<(), &'static str> {
        let Some(m) = self.manifest.clone() else { return Ok(()) };
        let uid = sched::current_user();
        let own = format!("{DATA}/{uid}-{}", self.app.trim_start_matches('/').replace('/', "-"));
        sched::directly(|| {
            storage::system_folder(DATA, fs::ROOT, fs::READ)?;
            storage::system_folder(&own, uid, 0)?;
            self.kept = storage::find(&own, |_, dir| !dir)?.iter().map(|(_, e)| e.size).sum();
            Ok::<_, &'static str>(())
        })?;
        self.folders.push((".".into(), own.clone()));
        self.live.push(own);
        for (right, on) in &m.wants {
            if !matches!(right, Right::Files | Right::Direct) {
                continue;
            }
            let path = match on.strip_prefix('~') {
                Some(rest) => format!("{}{rest}", users::home(uid).trim_end_matches('/')),
                None => on.trim_end_matches('/').into(),
            };
            // At once and unseen it must not reach other apps, nor what it was allowed.
            if *right == Right::Direct && (within(&path, FOLDER) || within(FOLDER, &path)) {
                guests::decided(self.id, *right, on, false);
                continue;
            }
            if self.permit(*right, on).is_ok() {
                if *right == Right::Direct {
                    self.live.push(path.clone());
                } else if sched::current_held().is_none() {
                    sched::hold_job(storage::hold(name)?);
                }
                self.folders.push((on.clone(), if path.is_empty() { "/".into() } else { path }));
            }
        }
        Ok(())
    }
}

impl wasm::Host for Output {
    fn write(&mut self, _: u32, bytes: &[u8]) {
        for &b in bytes {
            match b {
                b'\n' => self.flush(),
                // One line per message; longer ones are split.
                _ if self.line.len() >= 90 => {
                    self.flush();
                    self.line.push(b);
                }
                _ => self.line.push(b),
            }
        }
    }
    fn now(&self) -> u64 {
        cpu::micros_since(0).saturating_mul(1000)
    }
    fn random(&mut self, buf: &mut [u8]) {
        for part in buf.chunks_mut(32) {
            part.copy_from_slice(&cpu::random()[..part.len()]);
        }
    }
    fn folders(&self) -> Vec<(String, String)> {
        self.folders.clone()
    }
    fn stat(&mut self, path: &str) -> Result<Item, Fault> {
        // A folder it was given can lie where its user may not list.
        self.on(path, || storage::stat(path)).map(|e| Item { name: e.name, dir: e.dir, size: e.size })
    }
    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, Fault> {
        self.on(path, || storage::read(path, limit))
    }
    fn save(&mut self, path: &str, data: &[u8]) -> Result<(), Fault> {
        self.may_change(path)?;
        let own = self.live.first().is_some_and(|own| within(path, own));
        let old = if own { self.on(path, || storage::stat(path)).map_or(0, |e| e.size) } else { 0 };
        let kept = self.kept - old.min(self.kept) + data.len() as u64;
        if own && kept > MAX_DATA {
            return Err(Fault::Full);
        }
        self.on(path, || storage::write(path, data))?;
        if own {
            self.kept = kept;
        }
        Ok(())
    }
    fn list(&mut self, path: &str) -> Result<Vec<Item>, Fault> {
        let list = self.on(path, || storage::list(path))?;
        Ok(list.into_iter().map(|e| Item { name: e.name, dir: e.dir, size: e.size }).collect())
    }
    fn make_dir(&mut self, path: &str) -> Result<(), Fault> {
        self.may_change(path)?;
        self.on(path, || storage::make_dir(path))
    }
    fn remove(&mut self, path: &str) -> Result<(), Fault> {
        self.may_change(path)?;
        let size = self.on(path, || storage::stat(path))?.size;
        self.on(path, || storage::remove(path))?;
        if self.live.first().is_some_and(|own| within(path, own)) {
            self.kept = self.kept.saturating_sub(size);
        }
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Fault> {
        self.may_change(from)?;
        self.may_change(to)?;
        // Between a live folder and held changes there is no one step that does it.
        let place = |p: &str| self.live.iter().position(|l| within(p, l));
        if place(from) != place(to) {
            return Err(Fault::NotSupported);
        }
        self.on(from, || storage::rename(from, to))
    }

    fn sleep(&mut self, micros: u64) {
        sched::sleep(micros.div_ceil(10_000).min(360_000));
    }
    fn show(&mut self, list: &[u8]) -> Result<(), Fault> {
        guests::show(self.id, list)
    }
    fn wait(&mut self, ms: i32) -> Vec<u8> {
        guests::wait(self.id, ms)
    }
    fn get(&mut self, url: &str) -> Result<Vec<u8>, Fault> {
        let (host, port, _) = net::parse_url(url).map_err(|_| Fault::Invalid)?;
        self.permit(Right::Network, &format!("{host}:{port}"))?;
        net::get(url, MAX_GET).map_err(|_| Fault::Broken)
    }
    fn ask(&mut self, question: &str) -> Result<String, Fault> {
        self.permit(Right::Model, "")?;
        agents::answer(question, &mut || false).map_err(|_| Fault::Broken)
    }
    fn called(&mut self, name: &'static str, refused: Option<Fault>) {
        guests::called(self.id, name, matches!(refused, Some(Fault::Denied | Fault::Outside | Fault::NoSuchCall)));
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if !self.line.is_empty() {
            self.flush();
        }
    }
}

/// What `name` means: the app's file, what its rights are kept under, and its manifest.
fn find(name: &str) -> Result<(String, String, Option<Manifest>), String> {
    let text = |path: &str| -> Option<String> { String::from_utf8(storage::read(path, 16 << 10).ok()?).ok() };
    let installed = !name.contains(['/', '.']) && !RESERVED.contains(&name);
    if let Some(version) = installed.then(|| text(&format!("{FOLDER}/{name}/current"))).flatten() {
        // Only root can put something there, so the name means the same for good.
        let folder = format!("{FOLDER}/{name}/{}", version.trim());
        let m = Manifest::parse(&text(&format!("{folder}/app.toml")).ok_or("its app.toml is missing")?)?;
        return Ok((format!("{folder}/{}", m.run), name.into(), Some(m)));
    }
    let path = if name.starts_with('/') { name.trim_end_matches('/').into() } else { format!("{FOLDER}/{name}") };
    if path.contains(char::is_control) {
        return Err("the name has special characters".into());
    }
    if storage::is_dir(&path) == Ok(true) {
        let m = Manifest::parse(&text(&format!("{path}/app.toml")).ok_or("there is no app.toml in this folder")?)?;
        return Ok((format!("{path}/{}", m.run), path, Some(m)));
    }
    let (folder, file) = path.rsplit_once('/').unwrap_or(("", &path));
    // A file next to an `app.toml` that names it. In the shared folder for loose
    // apps, one file must not speak for the others.
    let m = if folder == FOLDER { None } else { text(&format!("{folder}/app.toml")) };
    let m = m.map(|t| Manifest::parse(&t)).transpose()?.filter(|m| m.run == file);
    Ok((path.clone(), folder.into(), m))
}

pub fn run(id: u32) -> Text {
    // Another core can get here before `start` has written the line down.
    let line = STARTING.with(|()| LINES.with(|l| l.iter().find(|(job, _)| *job == id).map(|(_, t)| *t)));
    let Some(line) = line else {
        return Text::new(format_args!("lost its command line"));
    };
    let direct = line.as_str().split_whitespace().any(|a| a == DIRECT);
    let args: Vec<&str> = line.as_str().split_whitespace().filter(|a| *a != DIRECT).collect();
    let Some(&name) = args.first() else { return Text::new(format_args!("no app given")) };
    let budget = sched::jobs().iter().find(|j| j.id == id).map_or(16 << 20, |j| j.mem);
    let (bytes, app, manifest) = if name == "hello" || name == "hello.wasm" {
        (HELLO.to_vec(), "hello".into(), None)
    } else {
        let (path, app, manifest) = match find(name) {
            Ok(f) => f,
            Err(e) => return Text::new(format_args!("{name}: {e}")),
        };
        if let Some(need) = manifest.as_ref().map(|m| m.memory).filter(|&m| m > budget) {
            return Text::new(format_args!("{name} needs {} MB: app {name} --mem {}M", need >> 20, need.div_ceil(1 << 20)));
        }
        match storage::read(&path, budget / 2) {
            Ok(b) => (b, app, manifest),
            Err(e) => return Text::new(format_args!("{path}: {e}")),
        }
    };
    if bytes.starts_with(b"MZ") {
        // What a program does to files waits for a yes, unless its user said --direct.
        if sched::current_held().is_none() && !direct {
            match storage::hold(name) {
                Ok(held) => sched::hold_job(held),
                Err(e) => return Text::new(format_args!("{name}: {e}")),
            }
        }
        return crate::windows::run(id, &args.join(" "), &bytes);
    }
    guests::begin(id, &app);
    // Leave room for the interpreter's own tables next to the app's memory.
    let memory = budget.saturating_sub(bytes.len() * 4 + (2 << 20));
    let mut host = Output { id, line: Vec::new(), app, manifest, folders: Vec::new(), live: Vec::new(), kept: 0, decided: Vec::new() };
    if let Err(e) = host.open(name) {
        return Text::new(format_args!("{name}: {e}"));
    }
    let start = cpu::micros_since(0);
    let result = wasm::run(&bytes, &args, memory, Box::new(host));
    let ms = (cpu::micros_since(0) - start) / 1000;
    match result {
        Ok(code) => Text::new(format_args!("{name} exited with {code} after {ms} ms")),
        Err(e) => Text::new(format_args!("{name}: {e}")),
    }
}
