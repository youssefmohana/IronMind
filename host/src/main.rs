//! `iron-host`: a build machine for IronMind. It receives the files of a project, runs
//! the project's own compiler here, and sends output and results back.
//!
//!     iron-host <folder>          listens on port 7771, keeps projects in the folder
//!
//! On its first start it makes a key, `<folder>/key`; an IronMind machine needs it once:
//! `iron host add <address> <key>`. Whoever has the key can run code here, because
//! building a project runs its code. Give this program a user of its own, or a container.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;
use team::files::{give, safe, take, Listed, Peer, Store, BUILD_PORT, LARGEST};
use team::{Key, Kind, Wire, HELLO, MOST};

type Res<T> = Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

struct Connection {
    stream: TcpStream,
    wire: Wire,
    inbox: Vec<u8>,
}

fn random() -> Res<[u8; 32]> {
    let mut b = [0; 32];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(text)?;
    Ok(b)
}

impl Connection {
    fn accept(mut stream: TcpStream, key: &Key) -> Res<Self> {
        stream.set_nodelay(true).map_err(text)?;
        stream.set_read_timeout(Some(Duration::from_secs(20))).map_err(text)?;
        let secret = random()?;
        stream.write_all(&seal::public(&secret)).map_err(text)?;
        let mut theirs = [0; HELLO];
        stream.read_exact(&mut theirs).map_err(text)?;
        Ok(Connection { wire: Wire::new(key, &secret, &theirs, false)?, stream, inbox: Vec::new() })
    }

    /// Whether the other side is still there. It says nothing while a build runs.
    fn alive(&mut self) -> bool {
        let _ = self.stream.set_nonblocking(true);
        let mut b = [0; 1];
        let gone = matches!(self.stream.peek(&mut b), Ok(0)) || matches!(self.stream.peek(&mut b), Err(e) if e.kind() != ErrorKind::WouldBlock);
        let _ = self.stream.set_nonblocking(false);
        !gone
    }
}

impl Peer for Connection {
    fn send(&mut self, kind: Kind, text: &[u8]) -> Res<()> {
        let mut out = Vec::new();
        self.wire.seal(kind, text, &mut out);
        self.stream.write_all(&out).map_err(|e| e.to_string())
    }
    fn receive(&mut self) -> Res<(Kind, Vec<u8>)> {
        loop {
            if let Some(m) = self.wire.open(&mut self.inbox)? {
                return Ok(m);
            }
            let mut buf = [0; 64 << 10];
            match self.stream.read(&mut buf).map_err(text)? {
                0 => return Err("the other machine hung up".into()),
                n => self.inbox.extend_from_slice(&buf[..n]),
            }
        }
    }
}

/// A folder on this disk.
struct Folder {
    root: PathBuf,
    /// Which files count.
    wanted: fn(&str) -> bool,
}

/// What a project is made of. What was built from it stays, so that the next build is short.
fn sources(path: &str) -> bool {
    !path.starts_with("build/") && !path.split('/').any(|p| matches!(p, ".git" | "target" | "node_modules"))
}

/// What a build makes that IronMind can run.
fn results(path: &str) -> bool {
    let program = path.ends_with(".wasm") || path.ends_with(".exe");
    let place = path.strip_prefix("target/").map_or(path.starts_with("build/"), |p| p.contains("release/") && !p.contains("/deps/") && !p.contains("/build/"));
    program && place
}

impl Folder {
    fn walk(&self, folder: &Path, out: &mut Vec<Listed>) -> Res<()> {
        for e in fs::read_dir(folder).map_err(text)? {
            let path = e.map_err(text)?.path();
            let kind = fs::symlink_metadata(&path).map_err(text)?;
            let name = path.strip_prefix(&self.root).map_err(text)?.to_str().ok_or("a name is not UTF-8")?.to_string();
            // Links could lead out of the folder.
            if kind.is_dir() {
                self.walk(&path, out)?;
            } else if kind.is_file() && kind.len() <= LARGEST && (self.wanted)(&name) && safe(&name) {
                let mut sum = sh::Sha256::new();
                sum.add(&fs::read(&path).map_err(text)?);
                out.push(Listed { path: name, size: kind.len(), sum: sum.digest() });
            }
        }
        Ok(())
    }

    /// No part of the way may be a link: a project could have made one.
    fn at(&self, path: &str) -> Res<PathBuf> {
        let mut full = self.root.clone();
        for part in path.split('/') {
            full.push(part);
            if fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(format!("{path} goes through a link"));
            }
        }
        Ok(full)
    }
}

impl Store for Folder {
    fn list(&mut self) -> Res<Vec<Listed>> {
        let mut out = Vec::new();
        self.walk(&self.root, &mut out)?;
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }
    fn read(&mut self, path: &str) -> Res<Vec<u8>> {
        fs::read(self.at(path)?).map_err(text)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Res<()> {
        let full = self.at(path)?;
        fs::create_dir_all(full.parent().unwrap_or(&self.root)).map_err(text)?;
        fs::write(full, data).map_err(|e| format!("{path}: {e}"))
    }
    fn remove(&mut self, path: &str) -> Res<()> {
        fs::remove_file(self.at(path)?).map_err(text)
    }
}

/// The command for `what`: from the project's `iron.toml`, or the usual one.
fn usual(root: &Path, what: &str) -> Res<String> {
    if let Ok(t) = fs::read_to_string(root.join("iron.toml")) {
        let line = t.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == what);
        if let Some((_, v)) = line {
            return Ok(v.trim().trim_matches('"').into());
        }
    }
    let has = |f: &str| root.join(f).exists();
    let test = what == "test";
    if has("Cargo.toml") {
        if test {
            return Ok("cargo test --color never".into());
        }
        // For the sandbox, where this PC can build for it.
        let list = Command::new("rustup").args(["target", "list", "--installed"]).output();
        let wasm = list.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("wasm32-wasip1"));
        return Ok(format!("cargo build --release --color never{}", if wasm { " --target wasm32-wasip1" } else { "" }));
    }
    if has("package.json") {
        return Ok(if test { "npm test" } else { "npm run build" }.into());
    }
    if has("Makefile") {
        return Ok(if test { "make test" } else { "make" }.into());
    }
    let c = fs::read_dir(root).map_err(text)?.filter_map(|e| e.ok()?.file_name().into_string().ok()).any(|n| n.ends_with(".c"));
    if c && !test {
        return Ok("mkdir -p build && cc -O2 -Wall *.c -o build/program".into());
    }
    Err(format!("there is no Cargo.toml, package.json or Makefile that says how to {what}; add an iron.toml with: {what} = \"command\""))
}

/// Run it, sending its output as it comes. Ends with its caller.
fn run(c: &mut Connection, root: &Path, command: &str) -> Res<bool> {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new("sh")
        .args(["-c", &format!("exec 2>&1; {command}")])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(text)?;
    let mut out = child.stdout.take().ok_or("no output")?;
    let (send, parts) = channel();
    std::thread::spawn(move || {
        let mut buf = [0; 8 << 10];
        while let Ok(n @ 1..) = out.read(&mut buf) {
            if send.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut result = Ok(());
    while result.is_ok() {
        match parts.recv_timeout(Duration::from_millis(200)) {
            Ok(part) => result = part.chunks(MOST).try_for_each(|p| c.send(Kind::Out, p)),
            Err(RecvTimeoutError::Timeout) => result = if c.alive() { c.send(Kind::Alive, b"") } else { Err("the other machine hung up".into()) },
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if result.is_err() {
        // The whole group: a build has children of its own.
        let _ = Command::new("kill").args(["-9", &format!("-{}", child.id())]).status();
    }
    let status = child.wait().map_err(text)?;
    result?;
    Ok(status.success())
}

/// A word for a shell, taken literally.
fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

fn serve(c: &mut Connection, folder: &Path) -> Res<String> {
    let (Kind::Run, order) = c.receive()? else { return Err("the other machine said something unexpected".into()) };
    let order = String::from_utf8(order).map_err(text)?;
    let mut words = order.split('\n');
    let (what, project) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let args: Vec<String> = words.map(quote).collect();
    if !safe(project) || project.contains('/') || project.starts_with('.') || project == "key" {
        return Err("that is not a name for a project".into());
    }
    let root = folder.join(project);
    if what == "git" && args.first().is_some_and(|a| a == "'clone'") {
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).map_err(text)?;
        let [_, url] = args.as_slice() else { return Err("usage: iron git clone <address>".into()) };
        let ok = run(c, &root, &format!("git clone --progress -- {url} ."))?;
        give(c, &mut Folder { root, wanted: |_| true })?;
        return Ok(if ok { "ok" } else { "failed" }.into());
    }
    fs::create_dir_all(&root).map_err(text)?;
    let git = what == "git";
    let all: fn(&str) -> bool = if git { |p| !p.starts_with("target/") } else { sources };
    let took = take(c, &mut Folder { root: root.clone(), wanted: all }, true)?;
    let command = match what {
        "build" | "test" => format!("{} {}", usual(&root, what)?, args.join(" ")),
        "git" => format!("git {}", args.join(" ")),
        _ => return Err(format!("this build machine does not know '{what}'")),
    };
    println!("{project}: {took} new files, {command}");
    let ok = run(c, &root, &command)?;
    give(c, &mut Folder { root, wanted: if git { all } else { results } })?;
    Ok(if ok { "ok" } else { "failed" }.into())
}

fn main() -> Res<()> {
    let folder = PathBuf::from(std::env::args().nth(1).ok_or("usage: iron-host <folder>")?);
    fs::create_dir_all(&folder).map_err(text)?;
    let folder = folder.canonicalize().map_err(text)?;
    let file = folder.join("key");
    let words = match fs::read_to_string(&file) {
        Ok(k) => k.trim().to_string(),
        Err(_) => {
            use std::os::unix::fs::OpenOptionsExt;
            let k: String = random()?.iter().map(|b| format!("{b:02x}")).collect();
            fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).and_then(|mut f| f.write_all(k.as_bytes())).map_err(text)?;
            k
        }
    };
    let key = Key::new(&words)?;
    let listener = TcpListener::bind(("0.0.0.0", BUILD_PORT)).map_err(text)?;
    println!("projects are kept in {}. On IronMind: iron host add <this address> {words}", folder.display());
    for stream in listener.incoming() {
        let (key, folder) = (key.clone(), folder.clone());
        // One at a time for each project would do; compilers lock their folders themselves.
        std::thread::spawn(move || {
            let mut c = match stream.map_err(text).and_then(|s| Connection::accept(s, &key)) {
                Ok(c) => c,
                Err(e) => return eprintln!("refused: {e}"),
            };
            let end = serve(&mut c, &folder).unwrap_or_else(|e| format!("error: {e}"));
            println!("{end}");
            let _ = c.send(Kind::End, end.as_bytes());
        });
    }
    Ok(())
}
