//! The `iron` command: projects that are built on another computer (`build`), signed
//! packages, what sandboxed apps may do, and repairs by the language model.
//!
//! A package is installed into `/apps/<name>/<version>`, as one held change: complete
//! after a yes, or not at all. One line, `/apps/<name>/current`, says which version runs.

use crate::apps::{FOLDER, RESERVED};
use crate::build::{self, Outcome, STOPPED};
use crate::session::Kernel;
use crate::{agents, guests, net, sched, storage};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write;
use pack::package::{check, key_text, APP, INDEX};
use sh::{problems, Os, Problem};
use ui::Allow;
use wasm::Manifest;

type Res<T = String> = Result<T, String>;

const SOURCES: &str = "/apps/sources";
/// Packages by checksum, so that `iron.lock` can be installed again without a network.
const CACHE: &str = "/apps/cache";
const MOST: usize = 48 << 20;
const OLD_DAYS: u64 = 30;
/// Quiet time after a save before a build starts.
const QUIET_MS: u64 = 50;
/// How often the model may try to repair a test.
const TRIES: usize = 3;
/// Bytes of code in one question.
const CODE: usize = 1500;

const HELP: &str = "\
projects, built on a PC that runs iron-host:
  iron host [add <address> <key> | remove]   the PC to build on
  iron build                                 build the project in this folder
  iron test [name]                           run its tests, failures as file:line
  iron run [--direct] [file | -- args]       build, then run it here in the sandbox
  iron watch [build | test | run]            the same after each save
  iron fix <test>                            let the model repair a failing test, held
  iron git clone|fetch|pull|push ...         git over the network, with that PC's login
sandboxed apps (packages are installed by root):
  iron list                                  what is installed, and from where
  iron add <name | file | url> [--yes]       install a signed package
  iron update [name] [--yes]                 install newer versions
  iron back <name>                           return to the version before
  iron remove <name>
  iron lock, iron fetch                      note the versions here, get those of iron.lock
  iron source [add <url> <key> | remove <url>]   lists of packages
  iron allow [<n> once | always | no]        questions of apps, and answers
  iron forget <name>                         take back what was allowed for good
  iron inspect [job]                         what apps were allowed and did
";

pub fn command(os: &mut dyn Os, folder: &str, args: &[String]) -> Res {
    let words: Vec<&str> = args.iter().map(|a| a.as_str()).filter(|a| *a != "--yes").collect();
    let yes = words.len() < args.len();
    let me = sched::current_user();
    match words.as_slice() {
        ["build"] => made(build(os, folder, "build", &[])?),
        ["test"] => made(build(os, folder, "test", &[])?),
        ["test", name] => made(build(os, folder, "test", &[name.to_string()])?),
        ["run", rest @ ..] => run(os, folder, rest),
        ["watch"] => watch(os, folder, "build"),
        ["watch", "build"] => watch(os, folder, "build"),
        ["watch", "test"] => watch(os, folder, "test"),
        ["watch", "run"] => watch(os, folder, "run"),
        ["fix", test] => fix(os, folder, test),
        ["git", ..] => git(os, folder, &args[1..]),
        ["message", changes] => message(os, changes),
        ["host"] => build::host().map(|(a, _)| format!("projects are built on {a}\n")).map_err(text),
        ["host", "add", address, key] => {
            root()?;
            build::set_host(Some((address, key)))?;
            Ok(format!("projects are built on {address} from now on\n"))
        }
        ["host", "remove"] => {
            root()?;
            build::set_host(None)?;
            Ok("forgotten\n".into())
        }

        ["list"] => list(),
        ["add", what] => add(os, folder, what, yes),
        ["update"] => update(os, None, yes),
        ["update", name] => update(os, Some(name), yes),
        ["back", name] => back(name),
        ["remove", name] => remove(os, name),
        ["lock"] => lock(folder),
        ["fetch"] => fetch(os, folder),
        ["source"] => Ok(read(SOURCES).unwrap_or_else(|| "no lists of packages are known; packages from files can be installed\n".into())),
        ["source", "add", url, key] => {
            root()?;
            if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) || net::parse_url(url).is_err() {
                return Err("usage: iron source add <http://address/of/index> <key, 64 letters>".into());
            }
            let rest: String = sources().into_iter().filter(|s| s.0 != *url).map(|(u, k)| format!("{u} {k}\n")).collect();
            write(SOURCES, format!("{rest}{url} {}\n", key.to_ascii_lowercase()).as_bytes())?;
            Ok(String::new())
        }
        ["source", "remove", url] => {
            root()?;
            let rest: String = sources().into_iter().filter(|s| s.0 != *url).map(|(u, k)| format!("{u} {k}\n")).collect();
            write(SOURCES, rest.as_bytes())?;
            Ok(String::new())
        }

        ["allow"] => {
            let list = guests::questions(me).into_iter().map(|q| format!("{}  {} asks to {}\n", q.id, q.app, q.wants) + &reason(&q.why));
            let list: String = list.collect();
            Ok(if list.is_empty() { "no app asks for anything\n".into() } else { list + "answer with: iron allow <number> once | always | no\n" })
        }
        ["allow", id, answer] => {
            let answer = match *answer {
                "once" => Allow::Once,
                "always" => Allow::Always,
                "no" => Allow::No,
                _ => return Err("answer once, always or no".into()),
            };
            guests::answer(me, id.parse().map_err(|_| "say which question, see: iron allow")?, answer)?;
            Ok(String::new())
        }
        ["forget", app] => match guests::forget(me, app)? {
            0 => Err(format!("{app} was allowed nothing for good")),
            n => Ok(format!("{app} has to ask again for {n} thing{}\n", if n == 1 { "" } else { "s" })),
        },
        ["inspect"] => inspect(None),
        ["inspect", job] => inspect(Some(job.parse().map_err(|_| "say which job, see: iron inspect")?)),
        [] | ["help"] => Ok(HELP.into()),
        _ => Err("usage: iron help".into()),
    }
}

fn text(e: &str) -> String {
    e.into()
}

fn root() -> Res<()> {
    if sched::current_user() == fs::ROOT { Ok(()) } else { Err("only root may do this, see: su".into()) }
}

fn read(path: &str) -> Option<String> {
    String::from_utf8(storage::read(path, 1 << 20).ok()?).ok()
}

/// Write a file that everyone may read.
fn write(path: &str, data: &[u8]) -> Res<()> {
    Ok(storage::write(path, data)?)
}

fn reason(why: &str) -> String {
    if why.is_empty() { String::new() } else { format!("   its author says: {why}\n") }
}

// ---- Projects

fn build(os: &mut dyn Os, folder: &str, what: &'static str, args: &[String]) -> Res<(String, Outcome)> {
    let root = build::project(folder);
    let done = build::make(&root, what, args, os, &mut || false)?;
    Ok((root, done))
}

/// Its problems once more, short, under all that the compiler said.
fn made((root, done): (String, Outcome)) -> Res {
    if done.ok {
        return Ok(String::new());
    }
    let mut out = String::from("\n");
    for p in problems(&done.said) {
        let _ = writeln!(out, "{root}/{}:{}: {}", p.file, p.line, p.text);
    }
    Err(out + "failed")
}

/// The program that a project's build made.
fn program(root: &str) -> Res {
    let all = build::programs(root);
    // Built for the sandbox, if both are there.
    let kind = if all.iter().any(|p| p.ends_with(".wasm")) { ".wasm" } else { ".exe" };
    let list: Vec<&String> = all.iter().filter(|p| p.ends_with(kind)).collect();
    let [one] = list.as_slice() else {
        let names: Vec<&str> = list.iter().map(|p| p.as_str()).collect();
        return Err(match names.as_slice() {
            [] => "the build made no .wasm or .exe; a Rust project needs the target wasm32-wasip1 on the build machine".into(),
            _ => format!("it made more than one program, say which: iron run {}", names.join(" | ")),
        });
    };
    let path = format!("{root}/{one}");
    // With a manifest, it runs next to it and may ask for what that names.
    let Some(m) = read(&format!("{root}/app.toml")) else { return Ok(path) };
    let name = Manifest::parse(&m)?.run;
    let place = format!("{root}/build/app");
    for folder in [&format!("{root}/build"), &place] {
        if storage::is_dir(folder) != Ok(true) {
            storage::make_dir(folder)?;
        }
    }
    storage::write(&format!("{place}/app.toml"), m.as_bytes())?;
    storage::write(&format!("{place}/{name}"), &storage::read(&path, MOST)?)?;
    Ok(place)
}

fn app(path: &str, direct: bool, args: &[&str]) -> Res<Vec<String>> {
    if path.contains(' ') {
        return Err("a path with spaces cannot be run".into());
    }
    let direct: &[&str] = if direct { &["--direct"] } else { &[] };
    Ok(["app", path].iter().chain(args).chain(direct).map(|a| a.to_string()).collect())
}

fn run(os: &mut dyn Os, folder: &str, args: &[&str]) -> Res {
    let direct = args.first() == Some(&"--direct");
    let args = &args[direct as usize..];
    let (path, args) = match args {
        ["--", rest @ ..] => (None, rest),
        [file, rest @ ..] => (Some(if file.starts_with('/') { file.to_string() } else { format!("{}/{file}", folder.trim_end_matches('/')) }), rest),
        [] => (None, args),
    };
    let path = match path {
        Some(p) => p,
        None => {
            let done = build(os, folder, "build", &[])?;
            if !done.1.ok {
                return made(done);
            }
            program(&done.0)?
        }
    };
    let mut line = app(&path, direct, args)?;
    line.push("--wait".into());
    os.system(&line).unwrap_or(Ok(String::new()))
}

/// Build after each save, until Ctrl+C. Sleeps while nothing is written to the disk.
fn watch(os: &mut dyn Os, folder: &str, what: &str) -> Res {
    let root = build::project(folder);
    let mut running: Option<u32> = None;
    let mut last = None;
    loop {
        let commits = storage::commits();
        let now = build::state(&root);
        if last != Some(now) {
            // A save can be several files.
            let quiet = crate::cpu::uptime_ms() + QUIET_MS;
            while crate::cpu::uptime_ms() < quiet {
                sched::sleep(1);
            }
            let now = build::state(&root);
            last = Some(now);
            let mut seen = storage::commits();
            let mut newer = || {
                let commits = storage::commits();
                commits != seen && {
                    seen = commits;
                    build::state(&root) != now
                }
            };
            let step = if what == "test" { "test" } else { "build" };
            match build::make(&root, step, &[], os, &mut newer) {
                Ok(done) if done.ok => {
                    os.put(b"ok, waiting for the next save (Ctrl+C ends this)\n");
                    if what == "run" {
                        if let Some(job) = running.take() {
                            let _ = sched::kill(job);
                        }
                        let line = app(&program(&root)?, false, &[])?;
                        let said = os.system(&line).unwrap_or(Ok(String::new()))?;
                        running = said.split(' ').nth(1).and_then(|w| w.parse().ok());
                        os.put(said.as_bytes());
                    }
                }
                Ok(done) => {
                    let text = made((root.clone(), done)).unwrap_or_else(|e| e);
                    os.put(format!("{text}, waiting for the next save (Ctrl+C ends this)\n").as_bytes());
                }
                Err(e) if e == STOPPED && !os.interrupted() => os.put(b"saved again, starting over\n"),
                Err(e) => return Err(e),
            }
            continue;
        }
        while storage::commits() == commits {
            if os.interrupted() {
                return Ok(String::new());
            }
            sched::sleep(1);
        }
    }
}

fn git(os: &mut dyn Os, folder: &str, args: &[String]) -> Res {
    let clone = args.first().is_some_and(|a| a == "clone");
    let mut root = folder.to_string();
    if clone {
        let [_, url] = args else { return Err("usage: iron git clone <address>".into()) };
        let name = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("").trim_end_matches(".git");
        if !team::files::safe(name) || url.starts_with('-') {
            return Err("the address does not end with a name".into());
        }
        root = format!("{}/{name}", folder.trim_end_matches('/'));
        if storage::stat(&root).is_ok() {
            return Err(format!("{root} is there already"));
        }
    } else {
        while storage::is_dir(&format!("{root}/.git")) != Ok(true) {
            let up = root.rsplit_once('/').map_or("", |(p, _)| p);
            if up.is_empty() {
                return Err("this is not in a Git repository".into());
            }
            root = up.into();
        }
    }
    // Thousands of files, all at once or not at all.
    let id = os.hold("iron git")?;
    let result = (|| {
        if clone {
            storage::make_dir(&root)?;
        }
        build::make(&root, "git", args, os, &mut || false)
    })();
    os.release();
    match result {
        Ok(done) if done.ok || !clone => {
            os.accept(id)?;
            if done.ok { Ok(String::new()) } else { Err("git failed on the build machine".into()) }
        }
        Ok(_) => {
            os.discard(id, None)?;
            Err("nothing was cloned".into())
        }
        Err(e) => {
            os.discard(id, None)?;
            Err(e)
        }
    }
}

// ---- Help from the model

/// The function around `line` (from 0): its first line and the one after its last.
/// Counts braces, which is right for the code that people write.
fn around(lines: &[&str], line: usize) -> Option<(usize, usize)> {
    let is_head = |l: &str| l.contains("fn ") || l.contains("function ") || (l.ends_with('{') && l.contains('(') && !l.starts_with(char::is_whitespace));
    let head = (0..=line.min(lines.len().checked_sub(1)?)).rev().find(|&i| is_head(lines[i]))?;
    let mut depth = 0i32;
    let mut open = false;
    for (i, l) in lines.iter().enumerate().skip(head) {
        depth += l.matches('{').count() as i32 - l.matches('}').count() as i32;
        open |= l.contains('{');
        if open && depth <= 0 {
            return (line <= i).then_some((head, i + 1));
        }
    }
    None
}

/// Words that are followed by "(", without macros.
fn calls(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (i, _) in code.match_indices('(') {
        let before = &code[..i];
        let start = before.rfind(|c: char| !c.is_alphanumeric() && c != '_').map_or(0, |j| j + before[j..].chars().next().map_or(1, char::len_utf8));
        if start < i && !out.contains(&&before[start..]) {
            out.push(&before[start..]);
        }
    }
    out
}

/// Where the code is that a failed test is about: (file, first line, end).
fn suspect(root: &str, p: &Problem) -> Res<(String, usize, usize)> {
    let path = format!("{root}/{}", p.file);
    let here = read(&path).ok_or_else(|| format!("{path} cannot be read"))?;
    let lines: Vec<&str> = here.lines().collect();
    let (from, to) = around(&lines, p.line - 1).ok_or("the failure is not in a function")?;
    let is_test = from > 0 && lines[from - 1].contains("#[test]") || lines[from].contains("test");
    if !is_test {
        return Ok((path, from, to));
    }
    // The failing line first, then the rest of the test.
    let mut names = calls(lines.get(p.line - 1).copied().unwrap_or(""));
    let body = lines[from + 1..to].join("\n");
    names.extend(calls(&body));
    let all = storage::find(root, |path, dir| !dir && [".rs", ".js", ".ts", ".c"].iter().any(|e| path.ends_with(e)))?;
    for name in names {
        for (file, _) in all.iter().filter(|(p, _)| !p.contains("/target/") && !p.contains("/node_modules/")) {
            let Some(code) = read(file) else { continue };
            let lines: Vec<&str> = code.lines().collect();
            let head = |l: &&str| l.contains(&format!("fn {name}(")) || l.contains(&format!("fn {name}<")) || l.contains(&format!("function {name}("));
            if let Some(at) = lines.iter().position(|l| head(&l)) {
                if let Some((from, to)) = around(&lines, at) {
                    return Ok((file.clone(), from, to));
                }
            }
        }
    }
    Err("the code that the test is about was not found".into())
}

/// The new function with the first line of the old one: others call it as it is, and
/// small models leave out words such as `pub`.
fn with_head(old: &str, new: &str) -> String {
    match (old.find('{'), new.find('{')) {
        (Some(a), Some(b)) => format!("{}{}", &old[..a], &new[b..]),
        _ => new.into(),
    }
}

/// The code in an answer, if it is one whole function.
fn code_of(answer: &str) -> Option<&str> {
    let code = match answer.split_once("```") {
        Some((_, rest)) => rest.split_once('\n')?.1.split("```").next()?,
        None => answer,
    };
    let lines: Vec<&str> = code.lines().collect();
    let from = lines.iter().position(|l| l.contains("fn ") || l.contains("function ") || l.ends_with('{'))?;
    let (_, to) = around(&lines, from)?;
    let start: usize = code.split_inclusive('\n').take(from).map(str::len).sum();
    let len: usize = code.split_inclusive('\n').skip(from).take(to - from).map(str::len).sum();
    Some(code[start..start + len].trim_end())
}

/// Let the model change the function a test is about, at most `TRIES` times. Only a
/// change that passes the test is kept, held for review.
fn fix(os: &mut dyn Os, folder: &str, test: &str) -> Res {
    crate::chat::wants_agents()?;
    let id = os.hold(&format!("iron fix {test}"))?;
    let result = repair(os, folder, test);
    os.release();
    if !matches!(result, Ok(true)) {
        os.discard(id, None)?;
        result?;
        return Err("no fix found, nothing was changed".into());
    }
    Ok(format!("{test} passes, held as {id}: review {id}, then accept {id} or discard {id}\n"))
}

fn repair(os: &mut dyn Os, folder: &str, test: &str) -> Res<bool> {
    let root = build::project(folder);
    let args = [test.to_string()];
    let mut done = build::make(&root, "test", &args, os, &mut || false)?;
    if done.ok {
        return Err("the test passes already".into());
    }
    let p = problems(&done.said).into_iter().next().ok_or("the test says no file and line where it fails")?;
    let (file, from, to) = suspect(&root, &p)?;
    let before = read(&file).ok_or("the file cannot be read")?;
    let lines: Vec<&str> = before.lines().collect();
    let code = lines[from..to].join("\n");
    if code.len() > CODE {
        return Err(format!("{}:{} is too long for the model", file, from + 1));
    }
    os.put(format!("\nthe model repairs {file}:{}\n", from + 1).as_bytes());
    let mut why = p.text.clone();
    let place = read(&format!("{root}/{}", p.file)).unwrap_or_default();
    let line = place.lines().nth(p.line - 1).unwrap_or("").trim().to_string();
    for attempt in 1..=TRIES {
        let mut question = format!("This function has a bug:\n```\n{code}\n```\nThis check fails: {line}\n{why}\n");
        question.truncate(question.floor_char_boundary(CODE + 1200));
        question += "Answer with the corrected function only, in one code block.";
        let answer = agents::answer(&question, &mut || os.interrupted())?;
        let Some(new) = code_of(&answer).filter(|c| *c != code) else {
            why = "Your last answer changed nothing.".into();
            continue;
        };
        let new = &with_head(&code, new);
        os.put(format!("try {attempt}:\n{new}\n").as_bytes());
        let mut out = lines[..from].join("\n");
        if from > 0 {
            out.push('\n');
        }
        out += new;
        for l in &lines[to..] {
            out.push('\n');
            out += l;
        }
        out.push('\n');
        storage::write(&file, out.as_bytes())?;
        done = build::make(&root, "test", &args, os, &mut || false)?;
        // A name that matches no test passes too, but it failed before.
        if done.ok {
            return Ok(true);
        }
        why = problems(&done.said).into_iter().next().map_or(String::new(), |p| format!("Another try failed: {}", p.text));
    }
    Ok(false)
}

/// `??`: why the last command failed, in a few lines. `more` is a question about it.
pub fn explain(os: &mut Kernel, command: &str, more: &str) -> Res {
    if command.trim().is_empty() {
        return Err("run a command first, then ?? explains what it said".into());
    }
    let command = &command[..command.floor_char_boundary(400)];
    let more = if more.is_empty() { "Explain in at most three short sentences what went wrong and what to type instead." } else { more };
    let question = format!("I typed this in a shell:\n$ {command}\nIt printed:\n{}\n{more}", os.said());
    let word = command.split_whitespace().next().unwrap_or("");
    match agents::answer(&question, &mut || os.interrupted()) {
        Ok(a) => Ok(format!("{}\n", a.trim())),
        // Without a model, what the command's help says.
        Err(e) => match sh::COMMANDS.iter().find(|c| c.name == word) {
            Some(c) => Ok(format!("{} - {}, usage: {} {}\n({e})\n", c.name, c.about, c.name, c.usage)),
            None => Err(e.into()),
        },
    }
}

/// A draft for a commit message, for `git commit` without one.
fn message(os: &mut dyn Os, changes: &str) -> Res {
    let changes = &changes[..changes.floor_char_boundary(CODE)];
    let answer = agents::answer(&format!("{changes}\nWrite a commit message for this change: one line of at most 60 letters, nothing else."), &mut || os.interrupted())?;
    let line = answer.lines().map(|l| l.trim_matches(|c: char| c == '`' || c == '"' || c == '*' || c == ' ')).find(|l| !l.is_empty()).ok_or("the model had no idea")?;
    Ok(format!("{}\n", &line[..line.floor_char_boundary(100)]))
}

// ---- Packages

/// The installed version of an app, if any.
fn current(name: &str) -> Option<String> {
    read(&format!("{FOLDER}/{name}/current")).map(|v| v.trim().into())
}

fn installed() -> Vec<String> {
    let all = storage::list(FOLDER).unwrap_or_default();
    all.into_iter().filter(|e| e.dir && !RESERVED.contains(&e.name.as_str()) && current(&e.name).is_some()).map(|e| e.name).collect()
}

fn list() -> Res {
    let mut out = String::from("hello  comes with the system\n");
    for name in installed() {
        let at = |f: &str| read(&format!("{FOLDER}/{name}/{f}")).unwrap_or_default();
        let before = at("previous");
        let _ = write!(out, "{name}  {}  key {}", at("current").trim(), at("key").get(..16).unwrap_or("?"));
        let _ = if before.is_empty() { writeln!(out) } else { writeln!(out, "  before: {}", before.trim()) };
    }
    Ok(out)
}

/// (address, key) of the lists of packages.
fn sources() -> Vec<(String, String)> {
    let all = read(SOURCES).unwrap_or_default();
    all.lines().filter_map(|l| l.split_once(' ')).map(|(u, k)| (u.into(), k.into())).collect()
}

struct Offer {
    name: String,
    version: String,
    sum: String,
    url: String,
}

/// What the lists offer now.
fn offers(os: &mut dyn Os) -> Res<Vec<Offer>> {
    let mut out = Vec::new();
    let sources = sources();
    if sources.is_empty() {
        return Err("no lists of packages are known, see: iron source".into());
    }
    for (url, key) in sources {
        let data = net::get(&url, 4 << 20).map_err(|e| format!("{url}: {e}"))?;
        let (signer, body) = check(INDEX, &data).map_err(|e| format!("{url}: {e}"))?;
        if key_text(&signer) != key {
            return Err(format!("{url}: signed with another key than the one you added, nothing was used"));
        }
        let body = core::str::from_utf8(body).map_err(|_| "the list is not text")?;
        let mut lines = body.lines();
        let date: u64 = lines.next().and_then(|l| l.strip_prefix("date ")).and_then(|d| d.parse().ok()).ok_or("the list has no date")?;
        let days = os.time().saturating_sub(date) / 86_400;
        if days > OLD_DAYS {
            os.put(format!("warning: the list at {url} is {days} days old, newer versions may be hidden from you\n").as_bytes());
        }
        let base = url.rsplit_once('/').map_or("", |(b, _)| b);
        for l in lines {
            let mut w = l.split(' ').map(String::from);
            let (Some(name), Some(version), Some(sum), Some(file)) = (w.next(), w.next(), w.next(), w.next()) else { return Err("the list is damaged".into()) };
            out.push(Offer { name, version, sum, url: format!("{base}/{file}") });
        }
    }
    Ok(out)
}

fn sum_of(data: &[u8]) -> String {
    let mut sum = sh::Sha256::new();
    sum.add(data);
    key_text(&sum.digest())
}

/// A package by its checksum, from the cache if it is there.
fn package(o: &Offer) -> Res<Vec<u8>> {
    let kept = format!("{CACHE}/{}", o.sum);
    if let Ok(data) = storage::read(&kept, MOST) {
        if sum_of(&data) == o.sum {
            return Ok(data);
        }
    }
    let data = net::get(&o.url, MOST)?;
    if sum_of(&data) != o.sum {
        return Err(format!("{} is not what the list says, nothing was installed", o.url));
    }
    Ok(data)
}

fn add(os: &mut dyn Os, folder: &str, what: &str, yes: bool) -> Res {
    root()?;
    let data = if what.starts_with("http://") {
        net::get(what, MOST)?
    } else if what.contains(['/', '.']) {
        let path = if what.starts_with('/') { what.into() } else { format!("{}/{what}", folder.trim_end_matches('/')) };
        storage::read(&path, MOST).map_err(|e| format!("{path}: {e}"))?
    } else {
        let offer = offers(os)?.into_iter().find(|o| o.name == what).ok_or_else(|| format!("no list has {what}, see: iron source"))?;
        package(&offer)?
    };
    install(os, &data, yes, None)
}

fn update(os: &mut dyn Os, only: Option<&str>, yes: bool) -> Res {
    root()?;
    let offers = offers(os)?;
    let mut out = String::new();
    for name in installed().into_iter().filter(|n| only.is_none_or(|o| o == n)) {
        let Some(o) = offers.iter().find(|o| o.name == name) else { continue };
        if current(&name).is_some_and(|v| v != o.version) {
            out += &install(os, &package(o)?, yes, Some(&name))?;
        }
    }
    Ok(if out.is_empty() { "everything is up to date\n".into() } else { out })
}

/// Unpack a package into a held change and say what it wants.
fn install(os: &mut dyn Os, data: &[u8], yes: bool, expected: Option<&str>) -> Res {
    let (key, body) = check(APP, data)?;
    let key = key_text(&key);
    let files = pack::deflate::gunzip(body, 2 * MOST)?;
    let files = pack::tar::entries(&files)?;
    let toml = files.iter().find(|f| f.path == "app.toml" && !f.dir).ok_or("the package has no app.toml")?;
    let m = Manifest::parse(core::str::from_utf8(toml.data).map_err(|_| "app.toml is not text")?)?;
    if RESERVED.contains(&m.name.as_str()) || expected.is_some_and(|e| e != m.name) {
        return Err(format!("the package calls itself {}, which is not allowed here", m.name));
    }
    if !files.iter().any(|f| f.path == m.run && !f.dir) {
        return Err(format!("the package lacks its program {}", m.run));
    }
    let base = format!("{FOLDER}/{}", m.name);
    if let Some(known) = read(&format!("{base}/key")) {
        if known.trim() != key {
            return Err(format!(
                "{} was signed with key {}... until now, and this package with {}...\nIts author changed the key, or it is not from its author. If you are sure: iron remove {}, then add it again.",
                m.name, &known[..16.min(known.len())], &key[..16], m.name
            ));
        }
    }
    let old = current(&m.name);
    if old.as_deref() == Some(m.version.as_str()) {
        return Err(format!("{} {} is installed already", m.name, m.version));
    }

    let id = os.hold(&format!("iron add {}", m.name))?;
    let done = place(&base, &m, &key, old.as_deref(), &files, data);
    os.release();
    if let Err(e) = done {
        os.discard(id, None)?;
        return Err(e);
    }
    let mut out = format!("{} {}, signed with key {}...\n", m.name, m.version, &key[..16]);
    for (right, on) in &m.wants {
        out += &format!("  it may ask to {}\n", right.words(on));
        out += &reason(m.reason(*right));
    }
    if m.wants.is_empty() {
        out += "  it asks for nothing: it has a folder of its own, and no access to yours\n";
    }
    if yes {
        os.accept(id)?;
        return Ok(out + &format!("installed, start it with: app {}\n", m.name));
    }
    Ok(out + &format!("nothing is installed yet: accept {id} installs it, discard {id} drops it\n"))
}

fn place(base: &str, m: &Manifest, key: &str, old: Option<&str>, files: &[pack::tar::Entry], data: &[u8]) -> Res<()> {
    let make = |path: &str| -> Res<()> {
        if storage::is_dir(path) != Ok(true) {
            storage::make_dir(path)?;
            storage::chmod(path, fs::READ)?;
        }
        Ok(())
    };
    let version = format!("{base}/{}", m.version);
    [FOLDER, CACHE, base, &version].into_iter().try_for_each(&make)?;
    for f in files {
        let path = format!("{version}/{}", f.path);
        for (i, _) in path.match_indices('/').filter(|(i, _)| *i > version.len()) {
            make(&path[..i])?;
        }
        if f.dir {
            make(&path)?;
        } else {
            write(&path, f.data)?;
        }
    }
    let sum = sum_of(data);
    write(&format!("{CACHE}/{sum}"), data)?;
    write(&format!("{version}.sum"), sum.as_bytes())?;
    write(&format!("{base}/key"), key.as_bytes())?;
    write(&format!("{base}/previous"), old.unwrap_or("").as_bytes())?;
    write(&format!("{base}/current"), m.version.as_bytes())?;
    // The last two stay.
    for e in storage::list(base)?.into_iter().filter(|e| e.dir && e.name != m.version && Some(e.name.as_str()) != old) {
        erase(&format!("{base}/{}", e.name))?;
        let _ = storage::remove(&format!("{base}/{}.sum", e.name));
    }
    Ok(())
}

/// Remove a folder with all that is in it.
fn erase(folder: &str) -> Res<()> {
    let mut all = storage::find(folder, |_, _| true)?;
    // What is inside comes before its folder.
    all.sort_by(|a, b| b.0.cmp(&a.0));
    for (path, _) in all {
        storage::remove(&path)?;
    }
    Ok(storage::remove(folder)?)
}

fn known(name: &str) -> Res {
    if !name.contains(['/', '.']) && !RESERVED.contains(&name) && current(name).is_some() {
        return Ok(format!("{FOLDER}/{name}"));
    }
    Err(format!("{name} is not installed, see: iron list"))
}

fn back(name: &str) -> Res {
    root()?;
    let base = known(name)?;
    let before = read(&format!("{base}/previous")).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).ok_or("there is no version before this one")?;
    let now = current(name).unwrap_or_default();
    write(&format!("{base}/previous"), now.as_bytes())?;
    write(&format!("{base}/current"), before.as_bytes())?;
    Ok(format!("{name} is {before} again, iron back {name} returns to {now}\n"))
}

fn remove(os: &mut dyn Os, name: &str) -> Res {
    root()?;
    let base = known(name)?;
    let id = os.hold(&format!("iron remove {name}"))?;
    let done = erase(&base);
    os.release();
    if let Err(e) = done {
        os.discard(id, None)?;
        return Err(e);
    }
    os.accept(id)?;
    Ok(format!("removed; what it kept is still in {FOLDER}/data\n"))
}

/// Write down which versions are installed here.
fn lock(folder: &str) -> Res {
    let mut out = String::new();
    for name in installed() {
        let version = current(&name).unwrap_or_default();
        let sum = read(&format!("{FOLDER}/{name}/{version}.sum")).ok_or_else(|| format!("{name} has no checksum"))?;
        let _ = writeln!(out, "{name} {version} {sum}");
    }
    storage::write(&format!("{}/iron.lock", folder.trim_end_matches('/')), out.as_bytes())?;
    Ok(out)
}

/// Install exactly what `iron.lock` names, and keep it for later.
fn fetch(os: &mut dyn Os, folder: &str) -> Res {
    root()?;
    let text = read(&format!("{}/iron.lock", folder.trim_end_matches('/'))).ok_or("there is no iron.lock here, make one with: iron lock")?;
    let mut offers: Option<Vec<Offer>> = None;
    let mut out = String::new();
    for l in text.lines() {
        let [name, version, sum] = l.split(' ').collect::<Vec<_>>()[..] else { return Err("iron.lock is damaged".into()) };
        if current(name).as_deref() == Some(version) {
            continue;
        }
        let mut offer = Offer { name: name.into(), version: version.into(), sum: sum.into(), url: String::new() };
        if storage::stat(&format!("{CACHE}/{sum}")).is_err() {
            if offers.is_none() {
                offers = Some(self::offers(os)?);
            }
            let found = offers.iter().flatten().find(|o| o.sum == sum).ok_or_else(|| format!("no list has {name} {version} any more"))?;
            offer.url = found.url.clone();
        }
        out += &install(os, &package(&offer)?, true, Some(name))?;
    }
    Ok(if out.is_empty() { "all of it is here\n".into() } else { out })
}

// ---- What apps did

fn inspect(job: Option<u32>) -> Res {
    let mut out = String::new();
    for r in guests::reports().into_iter().filter(|r| job.is_none_or(|j| j == r.job)) {
        let _ = writeln!(out, "job {}  {}  {}  {}", r.job, r.app, r.user, if r.active { "running" } else { "ended" });
        for (what, yes) in &r.rights {
            let _ = writeln!(out, "  {} {what}", if *yes { "may" } else { "may not" });
        }
        for (name, count, refused) in &r.calls {
            let _ = write!(out, "  {name} {count}");
            let _ = if *refused > 0 { writeln!(out, ", {refused} refused") } else { writeln!(out) };
        }
    }
    for (app, right, on) in guests::kept(sched::current_user()) {
        let _ = writeln!(out, "always: {app} {right} {on}");
    }
    Ok(if out.is_empty() { "no sandboxed app ran yet\n".into() } else { out })
}
