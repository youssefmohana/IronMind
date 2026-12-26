//! Runs commands: expands words, connects pipes and files, and follows loops.

use crate::options::Options;
use crate::parse::{self, Node, Part, To, Word};
use crate::regex::wild;
use crate::{info, math, resolve, Errors, Flow, Os, Shell, LIMIT, MAX_VALUE, MAX_VARS};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// The exit status of a command, or what went wrong.
pub type Res = Result<i32, String>;

pub struct Run<'a> {
    pub sh: &'a mut Shell,
    pub os: &'a mut dyn Os,
}

/// Characters, and whether each stands for itself.
type Field = Vec<(char, bool)>;

/// Show output in portions of this size.
const PORTION: usize = 4096;
/// Deepest nesting of commands. The task needs a stack to match.
const MAX_DEPTH: usize = 100;
pub const MAX_WORDS: usize = 100_000;

/// Write a line of output.
#[macro_export]
macro_rules! say {
    ($run:expr, $($t:tt)*) => { $run.emit(alloc::format!("{}\n", format_args!($($t)*)).as_bytes())? };
}

impl Run<'_> {
    // ---- Output

    pub fn emit(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.check()?;
        if self.sh.captured && self.sh.out.len() + bytes.len() > self.sh.limit {
            self.sh.flow = Flow::Full;
            return self.check();
        }
        self.sh.out.extend_from_slice(bytes);
        if !self.sh.captured && self.sh.out.len() >= PORTION {
            self.flush();
        }
        Ok(())
    }

    pub fn flush(&mut self) {
        if !self.sh.captured && !self.sh.out.is_empty() {
            self.os.put(&self.sh.out);
            self.sh.out.clear();
        }
    }

    /// Fails once the user pressed Ctrl+C. Long work calls this now and then.
    pub fn check(&mut self) -> Result<(), String> {
        if self.sh.flow == Flow::Full {
            return Err(String::new());
        }
        if self.sh.flow == Flow::Stop || self.os.interrupted() {
            self.sh.flow = Flow::Stop;
            return Err(String::new());
        }
        Ok(())
    }

    /// Show an error message. The command goes on.
    pub fn complain(&mut self, name: &str, text: &str) {
        self.sh.trouble = true;
        if text.is_empty() {
            return;
        }
        let line = format!("{name}: {text}\n");
        match &mut self.sh.errors {
            Errors::Kept(buffer) => {
                buffer.extend_from_slice(line.as_bytes());
                if buffer.len() > LIMIT {
                    self.sh.flow = Flow::Stop;
                }
            }
            Errors::Output => {
                let _ = self.emit(line.as_bytes());
            }
            Errors::Screen => {
                self.flush();
                let line = if self.sh.color { format!("\x1b[31m{line}\x1b[0m") } else { line };
                self.os.put(line.as_bytes());
            }
        }
    }

    /// Show a line about the command itself, where errors go.
    pub fn note(&mut self, text: &str) {
        let line = format!("{text}\n");
        match &mut self.sh.errors {
            Errors::Kept(buffer) => buffer.extend_from_slice(line.as_bytes()),
            _ => self.os.put(line.as_bytes()),
        }
    }

    /// Whether output goes to a pipe or file and not to the screen.
    pub fn piped(&self) -> bool {
        self.sh.captured
    }

    /// Text in a color, if the output can show it.
    pub fn tint(&self, code: &str, text: &str) -> String {
        if self.sh.color && !self.sh.captured {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.into()
        }
    }

    /// Run `f` and return what it wrote.
    pub fn capture(&mut self, f: impl FnOnce(&mut Self)) -> Result<Vec<u8>, String> {
        let (out, more) = self.capture_part(LIMIT, f);
        if more { Err("there is too much output".into()) } else { Ok(out) }
    }

    /// Run `f` until it wrote `limit` bytes. Returns them, and whether there was more.
    fn capture_part(&mut self, limit: usize, f: impl FnOnce(&mut Self)) -> (Vec<u8>, bool) {
        let limit = core::mem::replace(&mut self.sh.limit, limit);
        self.flush();
        let out = core::mem::take(&mut self.sh.out);
        let captured = core::mem::replace(&mut self.sh.captured, true);
        f(self);
        self.sh.captured = captured;
        self.sh.limit = limit;
        let more = self.sh.flow == Flow::Full;
        if more {
            self.sh.flow = Flow::Go;
        }
        (core::mem::replace(&mut self.sh.out, out), more)
    }

    // ---- Files

    pub fn path(&self, path: &str) -> String {
        resolve(&self.sh.folder, path)
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
        let full = self.path(path);
        if path == "-" {
            return self.input();
        }
        if full == "/dev/null" {
            return Ok(Vec::new());
        }
        self.os.read(&full, LIMIT).map_err(|e| format!("{path}: {e}"))
    }

    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let full = self.path(path);
        if full == "/dev/null" {
            return Ok(());
        }
        self.os.write(&full, data).map_err(|e| format!("{path}: {e}"))
    }

    pub fn append(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let full = self.path(path);
        let mut old = if self.os.info(&full).is_ok() { self.read(path)? } else { Vec::new() };
        old.extend_from_slice(data);
        self.write(path, &old)
    }

    /// What a pipe or `<` supplies.
    pub fn piped_input(&mut self) -> Option<Vec<u8>> {
        let (data, at) = self.sh.input.as_mut()?;
        let mut rest = core::mem::take(data);
        rest.drain(..core::mem::take(at));
        Some(rest)
    }

    pub fn input(&mut self) -> Result<Vec<u8>, String> {
        self.piped_input().ok_or("name a file, or send text with a pipe: echo hi | ...".into())
    }

    /// The contents of all files, or of the pipe if there are none. Skips files
    /// that cannot be read.
    pub fn inputs(&mut self, command: &str, files: &[String]) -> Result<Vec<(String, Vec<u8>)>, String> {
        if files.is_empty() {
            return Ok(Vec::from([(String::new(), self.input()?)]));
        }
        let mut list = Vec::new();
        let mut total = 0;
        for f in files {
            match self.read(f) {
                Ok(data) => {
                    total += data.len();
                    if total > 2 * LIMIT {
                        return Err("these files are too large together".into());
                    }
                    list.push((f.clone(), data));
                }
                Err(e) => self.complain(command, &e),
            }
        }
        Ok(list)
    }

    // ---- Variables

    pub fn var(&self, name: &str) -> Option<String> {
        let args = &self.sh.args;
        match name {
            "?" => Some(self.sh.status.to_string()),
            "#" => Some((args.len() - 1).to_string()),
            "@" | "*" => Some(args[1..].join(" ")),
            "PWD" => Some(self.sh.folder.clone()),
            "OLDPWD" => Some(self.sh.before.clone()),
            "COLUMNS" => Some(self.sh.width.to_string()),
            _ if name.starts_with(|c: char| c.is_ascii_digit()) => args.get(name.parse::<usize>().ok()?).cloned(),
            _ => self.sh.vars.get(name).cloned(),
        }
    }

    pub fn set_var(&mut self, name: &str, value: String) -> Result<(), String> {
        if value.len() > MAX_VALUE {
            return Err(format!("the value of {name} is too long"));
        }
        if self.sh.vars.len() >= MAX_VARS && !self.sh.vars.contains_key(name) {
            return Err("there are too many variables".into());
        }
        self.sh.vars.insert(name.into(), value);
        Ok(())
    }

    pub fn calculate(&mut self, text: &str) -> Result<i64, String> {
        // `$x` and `x` mean the same here.
        let text = self.join(&quoted(text)?)?;
        math::whole(&text, &|name| self.var(name).and_then(|v| v.trim().parse().ok()).unwrap_or(0))
    }

    // ---- Words

    fn output_of(&mut self, text: &str) -> Result<String, String> {
        let node = parse::parse(text).map_err(|e| match e {
            parse::Error::Unfinished => "'$(' holds an unfinished command".into(),
            parse::Error::Wrong(e) => e,
        })?;
        let out = self.capture(|run| run.apart(&node))?;
        let mut text = String::from_utf8_lossy(&out).into_owned();
        text.truncate(text.trim_end_matches('\n').len());
        Ok(text)
    }

    /// The value of a part that is not plain text.
    fn value(&mut self, part: &Part) -> Result<String, String> {
        Ok(match part {
            Part::Text(t, _) => t.clone(),
            Part::Command(text, _) => self.output_of(text)?,
            Part::Math(text) => self.calculate(text)?.to_string(),
            Part::Var(name, op, argument, _) => {
                let value = self.var(name);
                let set = value.as_ref().is_some_and(|v| !v.is_empty());
                let value = value.unwrap_or_default();
                match *op {
                    "" => value,
                    "length" => value.chars().count().to_string(),
                    ":-" if set => value,
                    ":-" => self.join(argument)?,
                    ":+" if set => self.join(argument)?,
                    ":+" => value,
                    _ => {
                        let mut wanted = Field::new();
                        for p in argument {
                            let literal = matches!(p, Part::Text(_, true));
                            wanted.extend(self.value(p)?.chars().map(|c| (c, literal)));
                        }
                        cut(&value, &wanted, op)
                    }
                }
            }
        })
    }

    /// A word as one text, without splitting or wildcards.
    fn join(&mut self, word: &[Part]) -> Result<String, String> {
        let mut out = String::new();
        for (i, p) in word.iter().enumerate() {
            match p {
                Part::Text(t, false) if i == 0 => out += &self.home(t),
                p => out += &self.value(p)?,
            }
        }
        Ok(out)
    }

    /// Replace `~` at the start.
    fn home(&self, text: &str) -> String {
        match text.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                let home = self.var("HOME").unwrap_or_default();
                let joined = format!("{}{rest}", home.trim_end_matches('/'));
                if joined.is_empty() {
                    "/".into()
                } else {
                    joined
                }
            }
            _ => text.into(),
        }
    }

    pub fn expand(&mut self, words: &[Word]) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for word in words {
            for word in braces(word)? {
                for field in self.fields(&word)? {
                    self.glob(field, &mut out)?;
                    if out.len() > MAX_WORDS {
                        return Err("there are too many words".into());
                    }
                }
            }
        }
        Ok(out)
    }

    fn fields(&mut self, word: &Word) -> Result<Vec<Field>, String> {
        let mut done = Vec::new();
        let mut field = Field::new();
        // Empty fields only count if they were quoted.
        let mut real = false;
        for (i, part) in word.iter().enumerate() {
            let quoted = match part {
                Part::Text(_, q) | Part::Command(_, q) | Part::Var(_, _, _, q) => *q,
                Part::Math(_) => true,
            };
            match part {
                Part::Var(name, "", _, true) if name == "@" => {
                    let args = self.sh.args[1..].to_vec();
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            done.push(core::mem::take(&mut field));
                        }
                        field.extend(a.chars().map(|c| (c, true)));
                        real = true;
                    }
                }
                Part::Text(t, false) => {
                    let text = if i == 0 { self.home(t) } else { t.clone() };
                    field.extend(text.chars().map(|c| (c, false)));
                }
                part if quoted => {
                    field.extend(self.value(part)?.chars().map(|c| (c, true)));
                    // "$@" without arguments leaves empty quotes around it.
                    let around = word.iter().any(|p| matches!(p, Part::Var(n, "", _, true) if n == "@"));
                    real |= !around;
                }
                part => {
                    for c in self.value(part)?.chars() {
                        if !c.is_whitespace() {
                            field.push((c, false));
                        } else if real || !field.is_empty() {
                            done.push(core::mem::take(&mut field));
                            real = false;
                        }
                        if done.len() > MAX_WORDS {
                            return Err("there are too many words".into());
                        }
                    }
                }
            }
        }
        if real || !field.is_empty() {
            done.push(field);
        }
        Ok(done)
    }

    /// Replace wildcards with the files that match. Without any, the text stays.
    fn glob(&mut self, field: Field, out: &mut Vec<String>) -> Result<(), String> {
        let special = |f: &[(char, bool)]| {
            let has = |x| f.iter().position(|c| *c == (x, false));
            has('*').is_some() || has('?').is_some() || has('[').zip(has(']')).is_some_and(|(a, b)| a < b)
        };
        let text = |f: &[(char, bool)]| f.iter().map(|c| c.0).collect::<String>();
        if !special(&field) {
            out.push(text(&field));
            return Ok(());
        }
        // Beginnings of paths, as the user would write them.
        let mut found = Vec::from([String::new()]);
        let parts: Vec<&[(char, bool)]> = field.split(|c| c.0 == '/').collect();
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let end = if last { "" } else { "/" };
            if !special(part) {
                found.iter_mut().for_each(|f| *f += &(text(part) + end));
                continue;
            }
            let mut next = Vec::new();
            for start in found {
                self.check()?;
                let folder = self.path(&start);
                for item in self.os.list(&folder).unwrap_or_default() {
                    let name: Vec<char> = item.name.chars().collect();
                    let hidden = name.first() == Some(&'.') && part[0].0 != '.';
                    if (last || item.dir) && !hidden && wild(part, &name) {
                        next.push(format!("{start}{}{end}", item.name));
                    }
                }
            }
            found = next;
        }
        if !special(parts[parts.len() - 1]) {
            let mut real = Vec::new();
            for f in found {
                if self.os.info(&resolve(&self.sh.folder, &f)).is_ok() {
                    real.push(f);
                }
            }
            found = real;
        }
        found.sort();
        if found.is_empty() {
            found.push(text(&field));
        }
        out.append(&mut found);
        Ok(())
    }

    // ---- Commands

    /// Run a command so that its changes to variables and the folder do not stay.
    pub fn apart(&mut self, node: &Node) {
        self.separately(|run| run.exec(node));
    }

    pub fn separately(&mut self, f: impl FnOnce(&mut Self)) {
        let (folder, before) = (self.sh.folder.clone(), self.sh.before.clone());
        let (vars, args) = (self.sh.vars.clone(), self.sh.args.clone());
        f(self);
        (self.sh.folder, self.sh.before, self.sh.vars, self.sh.args) = (folder, before, vars, args);
        if !matches!(self.sh.flow, Flow::Stop | Flow::Full) {
            self.sh.flow = Flow::Go;
        }
    }

    pub fn exec(&mut self, node: &Node) {
        self.sh.depth += 1;
        if self.sh.depth > MAX_DEPTH {
            self.complain("shell", "commands are nested too deeply");
            (self.sh.status, self.sh.flow) = (1, Flow::Stop);
        } else {
            self.exec_node(node);
        }
        self.sh.depth -= 1;
    }

    fn going(&mut self) -> bool {
        let _ = self.check();
        self.sh.flow == Flow::Go
    }

    /// After one round of a loop: whether to go on with the next.
    fn next_round(&mut self) -> bool {
        match self.sh.flow {
            Flow::Break(n) if n > 1 => {
                self.sh.flow = Flow::Break(n - 1);
                false
            }
            Flow::Continue(n) if n > 1 => {
                self.sh.flow = Flow::Continue(n - 1);
                false
            }
            Flow::Break(_) => {
                self.sh.flow = Flow::Go;
                false
            }
            Flow::Continue(_) => {
                self.sh.flow = Flow::Go;
                true
            }
            _ => self.going(),
        }
    }

    fn fail(&mut self, e: &str) {
        self.complain("shell", e);
        self.sh.status = 1;
    }

    fn exec_node(&mut self, node: &Node) {
        match node {
            Node::List(list) => {
                for n in list {
                    self.exec(n);
                    if !self.going() {
                        break;
                    }
                }
            }
            Node::And(a, b) | Node::Or(a, b) => {
                self.exec(a);
                let and = matches!(node, Node::And(..));
                if self.sh.flow == Flow::Go && (self.sh.status == 0) == and {
                    self.exec(b);
                }
            }
            Node::Apart(n) => self.apart(n),
            Node::If(branches, other) => {
                for (condition, body) in branches {
                    self.exec(condition);
                    if self.sh.flow != Flow::Go {
                        return;
                    }
                    if self.sh.status == 0 {
                        return self.exec(body);
                    }
                }
                self.sh.status = 0;
                if let Some(n) = other {
                    self.exec(n);
                }
            }
            Node::While(condition, body, until) => {
                let mut status = 0;
                loop {
                    self.exec(condition);
                    if self.sh.flow != Flow::Go || (self.sh.status == 0) == *until {
                        break;
                    }
                    self.exec(body);
                    status = self.sh.status;
                    if !self.next_round() {
                        break;
                    }
                }
                self.sh.status = status;
            }
            Node::For(name, words, body) => self.exec_for(name, words, body),
            Node::Function(name, body) => {
                if self.sh.functions.len() < MAX_VARS {
                    self.sh.functions.insert(name.clone(), body.clone());
                }
                self.sh.status = 0;
            }
            Node::Pipe(stages, not) => self.exec_pipe(stages, *not),
            Node::Redirect(inner, list) => {
                if let Err(e) = self.redirected(inner, list) {
                    self.fail(&e);
                }
            }
            Node::Simple { assigns, words } => {
                if let Err(e) = self.simple(assigns, words) {
                    self.fail(&e);
                }
            }
        }
    }

    fn exec_for(&mut self, name: &str, words: &[Word], body: &Node) {
        let words = match self.expand(words) {
            Ok(w) => w,
            Err(e) => return self.fail(&e),
        };
        self.sh.status = 0;
        for w in words {
            if let Err(e) = self.set_var(name, w) {
                return self.fail(&e);
            }
            self.exec(body);
            if !self.next_round() {
                break;
            }
        }
    }

    fn exec_pipe(&mut self, stages: &[Node], not: bool) {
        let mut outer = None;
        for (i, stage) in stages.iter().enumerate() {
            if i + 1 == stages.len() {
                self.exec(stage);
            } else {
                // `head` needs only the start, so do not make more than that.
                let head = matches!(&stages[i + 1], Node::Simple { words, .. }
                    if matches!(words.first().map(Vec::as_slice), Some([Part::Text(t, _)]) if t == "head"));
                let limit = if head { LIMIT / 8 } else { LIMIT };
                let (out, more) = self.capture_part(limit, |run| run.exec(stage));
                self.sh.more = more && head;
                if more && !head {
                    self.sh.input = outer;
                    return self.fail("there is too much output for a pipe");
                }
                let before = self.sh.input.replace((out, 0));
                if i == 0 {
                    outer = before;
                }
            }
            if self.sh.flow != Flow::Go {
                break;
            }
        }
        if stages.len() > 1 {
            self.sh.input = outer;
        }
        if not {
            self.sh.status = (self.sh.status == 0) as i32;
        }
    }

    fn simple(&mut self, assigns: &[(String, Word)], words: &[Word]) -> Result<(), String> {
        let before = self.sh.status;
        let words = self.expand(words)?;
        let mut old = Vec::new();
        for (name, word) in assigns {
            let value = self.join(word)?;
            old.push((name.clone(), self.sh.vars.get(name).cloned()));
            self.set_var(name, value)?;
        }
        if words.is_empty() {
            let ran = assigns.iter().any(|(_, w)| w.iter().any(|p| matches!(p, Part::Command(..))));
            self.sh.status = if ran { self.sh.status } else { 0 };
            return Ok(());
        }
        self.sh.status = before; // for `return` and `exit`
        self.command(&words);
        // In front of a command, variables are only for that command.
        for (name, value) in old {
            match value {
                Some(v) => self.sh.vars.insert(name, v),
                None => self.sh.vars.remove(&name),
            };
        }
        Ok(())
    }

    fn redirected(&mut self, inner: &Node, list: &[(To, Word)]) -> Result<(), String> {
        let mut input = None;
        let (mut output, mut errors, mut merge) = (None, None, false);
        for (to, word) in list {
            let name = self.join(word)?;
            if name.is_empty() && !matches!(to, To::Merge | To::Text) {
                return Err("the file name is empty".into());
            }
            match to {
                To::Input => input = Some((self.read(&name)?, 0)),
                To::Text => input = Some(((name + "\n").into_bytes(), 0)),
                To::Output | To::Append => {
                    // Find out before running anything.
                    let full = self.path(&name);
                    if self.os.info(&full).is_ok_and(|i| i.dir) {
                        return Err(format!("{name}: that is a folder"));
                    }
                    output = Some((name, *to == To::Append));
                }
                To::Errors => errors = Some(name),
                To::Merge => merge = true,
            }
        }
        let before = input.map(|i| self.sh.input.replace(i));
        let mode = match (&errors, merge) {
            (Some(_), _) => Some(Errors::Kept(Vec::new())),
            (None, true) => Some(Errors::Output),
            _ => None,
        };
        let old_errors = mode.map(|m| core::mem::replace(&mut self.sh.errors, m));
        let out = if output.is_some() {
            Some(self.capture(|run| run.exec(inner)))
        } else {
            self.exec(inner);
            None
        };
        if let Some(before) = before {
            self.sh.input = before;
        }
        if let Some(old) = old_errors {
            let kept = core::mem::replace(&mut self.sh.errors, old);
            if let (Some(name), Errors::Kept(text)) = (errors, kept) {
                self.write(&name, &text)?;
            }
        }
        if let (Some((name, append)), Some(data)) = (output, out.transpose()?) {
            if append {
                self.append(&name, &data)?;
            } else {
                self.write(&name, &data)?;
            }
        }
        Ok(())
    }

    /// Run a command with its arguments, and set the status.
    pub fn command(&mut self, args: &[String]) {
        if self.check().is_err() {
            return;
        }
        let name = args[0].as_str();
        if let Some(text) = self.sh.aliases.get(name).cloned() {
            let mut line = text.clone();
            for a in &args[1..] {
                line += &format!(" '{}'", a.replace('\'', "'\\''"));
            }
            let Ok(node) = parse::parse(&line) else { return self.fail("the alias is not a command") };
            // Without the alias itself, or it would never end.
            self.sh.aliases.remove(name);
            self.exec(&node);
            self.sh.aliases.entry(name.into()).or_insert(text);
            return;
        }
        if let Some(body) = self.sh.functions.get(name).cloned() {
            return self.call(args, &body);
        }
        self.sh.trouble = false;
        let result = match info::find(name) {
            Some(c) if args.len() == 2 && args[1] == "--help" && name != "echo" => info::describe(self, c),
            Some(c) => match c.run {
                Some(run) => run(self, args),
                None => return self.system(args),
            },
            None if name.contains('/') => return self.separately(|run| run.script(args)),
            None => {
                self.complain(name, &info::unknown(name));
                self.sh.status = 127;
                return;
            }
        };
        self.sh.status = match result {
            Ok(status) => status.max(self.sh.trouble as i32),
            Err(e) => {
                self.complain(name, &e);
                1
            }
        };
    }

    /// Run a command of the system itself.
    pub fn system(&mut self, args: &[String]) {
        self.flush();
        // The desktop does not know the current folder.
        let mut args = args.to_vec();
        if matches!(args[0].as_str(), "edit" | "nano" | "vi") && args.len() > 1 {
            args[1] = self.path(&args[1]);
        }
        if args[0] == "iron" {
            args.insert(1, self.path("."));
        }
        let args = args.as_slice();
        self.sh.status = match self.os.system(args) {
            Some(Ok(out)) => self.emit(out.as_bytes()).is_err() as i32,
            Some(Err(e)) => {
                self.complain(&args[0], &e);
                1
            }
            None => {
                self.complain(&args[0], "this does not work here");
                1
            }
        };
    }

    /// Run a function or script with its own `$1`, `$2` and so on.
    fn call(&mut self, args: &[String], body: &Node) {
        let before = core::mem::replace(&mut self.sh.args, args.to_vec());
        self.exec(body);
        self.sh.args = before;
        if self.sh.flow == Flow::Return {
            self.sh.flow = Flow::Go;
        }
    }

    /// Run the file `args[0]`.
    pub fn script(&mut self, args: &[String]) {
        let text = match self.read(&args[0]).map(String::from_utf8) {
            Ok(Ok(t)) if !t.contains('\0') => t,
            Ok(_) => return self.fail(&format!("{}: that is not a script", args[0])),
            Err(e) => return self.fail(&e),
        };
        match parse::parse(&text) {
            Ok(node) => {
                self.call(args, &node);
                if self.sh.flow == Flow::Exit {
                    self.sh.flow = Flow::Go; // ends the script only
                }
            }
            Err(parse::Error::Unfinished) => self.fail(&format!("{}: the script ends too early", args[0])),
            Err(parse::Error::Wrong(e)) => self.fail(&format!("{}: {e}", args[0])),
        }
    }

    pub fn options(&self, args: &[String], flags: &str) -> Result<Options, String> {
        Options::new(args, flags)
    }
}

/// Parse text as if it were in double quotes, for variables inside.
fn quoted(text: &str) -> Result<Word, String> {
    if !text.contains(['$', '`']) {
        return Ok(Vec::from([Part::Text(text.into(), true)]));
    }
    let wrong = || String::from("that is not a calculation");
    match parse::parse(&format!("x \"{text}\"")) {
        Ok(Node::List(mut list)) => match list.pop() {
            Some(Node::Simple { mut words, .. }) if words.len() == 2 => Ok(words.remove(1)),
            _ => Err(wrong()),
        },
        _ => Err(wrong()),
    }
}

/// `${name%pattern}` and the like.
fn cut(value: &str, wanted: &[(char, bool)], op: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let n = chars.len();
    let front = op.starts_with('#');
    let longest = op.len() == 2;
    let fits = |len: &usize| wild(wanted, if front { &chars[..*len] } else { &chars[n - len..] });
    let len = if longest { (0..=n).rev().find(fits) } else { (0..=n).find(fits) };
    let len = len.unwrap_or(0);
    if front {
        chars[len..].iter().collect()
    } else {
        chars[..n - len].iter().collect()
    }
}

/// `a{b,c}` becomes `ab ac`, and `{1..3}` becomes `1 2 3`.
fn braces(word: &Word) -> Result<Vec<Word>, String> {
    let mut done = Vec::new();
    let mut todo = Vec::from([word.clone()]);
    'words: while let Some(word) = todo.pop() {
        if done.len() + todo.len() > MAX_WORDS {
            return Err("there are too many words".into());
        }
        for (i, part) in word.iter().enumerate() {
            let Part::Text(t, false) = part else { continue };
            for (open, _) in t.match_indices('{') {
                let Some((options, after)) = choices(&t[open + 1..])? else { continue };
                for o in options.into_iter().rev() {
                    let mut new = word.clone();
                    new[i] = Part::Text(format!("{}{o}{after}", &t[..open]), false);
                    todo.push(new);
                }
                continue 'words;
            }
        }
        done.push(word);
    }
    Ok(done)
}

/// The choices in braces, and the text after them. Starts after the `{`.
fn choices(text: &str) -> Result<Option<(Vec<String>, &str)>, String> {
    let (mut level, mut start, mut list) = (0, 0, Vec::new());
    for (i, c) in text.char_indices() {
        match c {
            '{' => level += 1,
            '}' if level > 0 => level -= 1,
            ',' if level == 0 => {
                list.push(text[start..i].to_string());
                start = i + 1;
            }
            '}' => {
                let after = &text[i + 1..];
                if list.is_empty() {
                    return Ok(range(&text[..i])?.map(|l| (l, after)));
                }
                list.push(text[start..i].to_string());
                return Ok(Some((list, after)));
            }
            _ => {}
        }
    }
    Ok(None)
}

/// `1..5` or `a..e`, in both directions.
fn range(text: &str) -> Result<Option<Vec<String>>, String> {
    let Some((a, b)) = text.split_once("..") else { return Ok(None) };
    if let (Ok(a), Ok(b)) = (a.parse::<i64>(), b.parse::<i64>()) {
        if a.abs_diff(b) > MAX_WORDS as u64 {
            return Err("there are too many words".into());
        }
        let mut list: Vec<String> = (a.min(b)..=a.max(b)).map(|v| v.to_string()).collect();
        if a > b {
            list.reverse();
        }
        return Ok(Some(list));
    }
    match (a.as_bytes(), b.as_bytes()) {
        (&[a], &[b]) if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() => {
            let mut list: Vec<String> = (a.min(b)..=a.max(b)).map(|v| (v as char).to_string()).collect();
            if a > b {
                list.reverse();
            }
            Ok(Some(list))
        }
        _ => Ok(None),
    }
}
