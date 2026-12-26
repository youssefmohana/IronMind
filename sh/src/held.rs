//! `try`, `review`, `accept` and `discard`: changes to files that wait for a yes.

use crate::files::human;
use crate::run::{Res, Run};
use crate::{say, text, Changed, Flow};
use alloc::format;
use alloc::string::{String, ToString};

/// Largest file whose lines `review` compares.
const MAX_REVIEW: usize = 1 << 20;

impl Run<'_> {
    /// Run `f`, which changes many files, so that all its changes take effect
    /// together, or none if it fails or is stopped. One commit is also far faster
    /// than one for each file. Where changes cannot be held, they happen one by one.
    pub(crate) fn whole(&mut self, name: &str, f: impl FnOnce(&mut Self) -> Res) -> Res {
        let Ok(id) = self.os.hold(name) else { return f(self) };
        let result = f(self);
        self.os.release();
        if result.is_err() || self.sh.flow == Flow::Stop {
            self.os.discard(id, None)?;
            self.note(&format!("{name}: nothing was changed"));
            return result;
        }
        self.os.accept(id)?;
        result
    }
}

/// The changes to work on: the number given first, or the last ones held.
fn which<'a>(run: &mut Run, args: &'a [String]) -> Result<(u32, &'a [String]), String> {
    if let Some(id) = args.get(1).and_then(|a| a.parse().ok()) {
        return Ok((id, &args[2..]));
    }
    let last = run.os.held()?.last().ok_or("no changes are held")?.id;
    Ok((last, &args[1..]))
}

fn count(n: usize) -> String {
    format!("{n} change{}", if n == 1 { "" } else { "s" })
}

pub fn attempt(run: &mut Run, args: &[String]) -> Res {
    if args.len() < 2 {
        return Err("give it a command, for example: try mv docs old".into());
    }
    let name = args[1..].join(" ");
    let id = run.os.hold(&name)?;
    // Quoted, it may be more than one command.
    let quoted = ["sh".into(), "-c".into(), name.clone()];
    let words = if args.len() == 2 && name.contains(' ') { &quoted } else { &args[1..] };
    // A folder that it removes is still there afterwards, so stay in it.
    run.separately(|run| run.command(words));
    run.flush();
    run.os.release();
    let status = run.sh.status;
    let n = run.os.changes(id)?.len();
    if n == 0 {
        run.os.discard(id, None)?;
        run.note("no files changed");
    } else {
        let held = run.tint("1;35", &format!("{} held as {id}", count(n)));
        run.note(&format!("{held}: review {id}, then accept {id} or discard {id}"));
    }
    Ok(status)
}

fn mark(c: &Changed) -> (&'static str, &'static str) {
    match (&c.before, &c.after) {
        (None, _) => ("+", "32"),
        (_, None) => ("-", "31"),
        _ => ("~", "33"),
    }
}

pub fn review(run: &mut Run, args: &[String]) -> Res {
    if args.len() == 1 && run.os.held()?.len() != 1 {
        for h in run.os.held()? {
            say!(run, "{:>4}  {:<12} {:<8} {}", h.id, count(h.changes), h.owner, h.name);
        }
        return Ok(0);
    }
    let (id, rest) = which(run, args)?;
    let only = rest.first().map(|p| run.path(p));
    let list = run.os.changes(id)?;
    for c in &list {
        let (sign, color) = mark(c);
        let size = |i: &Option<crate::Item>| i.as_ref().map_or("-".to_string(), |i| if i.dir { "folder".into() } else { human(i.size) });
        let line = format!("{sign} {}  {} -> {}", c.path, size(&c.before), size(&c.after));
        say!(run, "{}", run.tint(color, &line));
    }
    for c in &list {
        run.check()?;
        let file = |i: &Option<crate::Item>| i.as_ref().is_some_and(|i| !i.dir);
        let wanted = only.as_ref().is_none_or(|p| c.path == *p || c.path.starts_with(&(p.clone() + "/")));
        if !wanted || !file(&c.before) && !file(&c.after) {
            continue;
        }
        let mut side = |before, there: bool| if there { run.os.read_held(id, before, &c.path, MAX_REVIEW) } else { Ok(Default::default()) };
        let (old, new) = (side(true, file(&c.before)), side(false, file(&c.after)));
        say!(run, "\n{}", run.tint("1", &c.path));
        match (old, new) {
            (Ok(a), Ok(b)) if a == b => say!(run, "the same text, other owner or rights"),
            (Ok(a), Ok(b)) if [&a, &b].iter().any(|t| core::str::from_utf8(t).is_err()) => say!(run, "not text"),
            (Ok(a), Ok(b)) => {
                if let Err(e) = text::differences(run, &a, &b) {
                    run.check()?;
                    say!(run, "{e}");
                }
            }
            (Err(e), _) | (_, Err(e)) => say!(run, "{e}"),
        }
    }
    Ok(0)
}

pub fn accept(run: &mut Run, args: &[String]) -> Res {
    let (id, rest) = which(run, args)?;
    if !rest.is_empty() {
        return Err("it takes all of them; first discard what you do not want".into());
    }
    let n = run.os.accept(id)?;
    say!(run, "accepted {}", count(n));
    Ok(0)
}

pub fn discard(run: &mut Run, args: &[String]) -> Res {
    let (id, rest) = which(run, args)?;
    if rest.is_empty() {
        run.os.discard(id, None)?;
        say!(run, "discarded {id}");
    }
    for p in rest {
        let full = run.path(p);
        run.os.discard(id, Some(&full)).map_err(|e| format!("{p}: {e}"))?;
        say!(run, "discarded {p}");
    }
    Ok(0)
}
