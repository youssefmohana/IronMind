//! The list of commands with their help, and commands about the system and the
//! shell itself.

use crate::files::{self, columns, human};
use crate::held;
use crate::run::{Res, Run};
use crate::time::{date as date_of, seconds, Date, DAYS, MONTHS};
use crate::{math, say, text, Flow, MAX_VALUE};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub struct Command {
    pub name: &'static str,
    group: usize,
    /// Arguments, for the help.
    pub usage: &'static str,
    pub about: &'static str,
    /// `None` for commands of the system, see `Os::system`.
    pub(crate) run: Option<fn(&mut Run, &[String]) -> Res>,
}

const GROUPS: [&str; 5] = ["Files", "Text", "System", "AI", "Shell"];

const fn c(name: &'static str, group: usize, usage: &'static str, about: &'static str, run: fn(&mut Run, &[String]) -> Res) -> Command {
    Command { name, group, usage, about, run: Some(run) }
}
const fn system(name: &'static str, group: usize, usage: &'static str, about: &'static str) -> Command {
    Command { name, group, usage, about, run: None }
}

/// Every command, by group.
pub const COMMANDS: &[Command] = &[
    c("ls", 0, "[-l] [-h] [-a] [-R] [-S] [-r] [-1] [path ...]", "list files", files::ls),
    c("cd", 0, "[folder | -]", "go to a folder", files::cd),
    c("pwd", 0, "", "show the current folder", files::pwd),
    c("cat", 0, "[-n] <file ...>", "show files", files::cat),
    c("less", 0, "<file ...>", "show files, then scroll with Page Up and Page Down", files::cat),
    c("more", 0, "<file ...>", "the same as less", files::cat),
    c("touch", 0, "<file ...>", "create empty files", files::touch),
    c("mkdir", 0, "[-p] [-v] <folder ...>", "create folders, with -p also their parents", files::mkdir),
    c("rmdir", 0, "<folder ...>", "delete empty folders", files::rmdir),
    c("rm", 0, "[-r] [-f] [-v] <path ...>", "delete files, with -r also folders", files::rm),
    c("cp", 0, "[-r] [-n] [-v] <from ...> <to>", "copy files, with -r also folders", files::cp),
    c("mv", 0, "[-n] [-v] <from ...> <to>", "move or rename", files::mv),
    c("tree", 0, "[-a] [-d] [-L depth] [folder ...]", "show folders as a tree", files::tree),
    c("chmod", 0, "<644|600|666|o+r|a-w> <file ...>", "who else may read or change files", files::chmod),
    c("chown", 0, "<user> <file ...>", "give files to another user (root only)", files::chown),
    c("find", 0, "[folder ...] [-name p] [-iname p] [-path p] [-type f|d] [-size +10k] [-empty] [-maxdepth n] [-delete] [-exec command {} \\;]", "search for files", files::find),
    c("du", 0, "[-h] [-s] [-a] [-d depth] [path ...]", "show how much space folders take, in KB", files::du),
    c("df", 0, "[-h]", "show free disk space", files::df),
    c("stat", 0, "<path ...>", "show details of a file", files::stat),
    c("file", 0, "<path ...>", "guess what a file holds", files::file),
    c("basename", 0, "<path> [ending]", "the last part of a path", files::basename),
    c("dirname", 0, "<path>", "a path without its last part", files::dirname),
    c("realpath", 0, "<path ...>", "the full path", files::realpath),
    c("write", 0, "<file> <text>", "write a line of text to a file", files::write),
    c("tee", 0, "[-a] <file ...>", "write the input to files and pass it on", files::tee),
    c("try", 0, "<command ...>", "run a command, but hold what it does to files until accept", held::attempt),
    c("review", 0, "[number] [path]", "show held changes, and the lines that differ", held::review),
    c("accept", 0, "[number]", "make held changes real, all of them or none", held::accept),
    c("discard", 0, "[number] [path ...]", "drop held changes, or only some paths", held::discard),
    system("edit", 0, "<file>", "open a file in the Editor window"),
    system("nano", 0, "<file>", "the same as edit"),
    system("vi", 0, "<file>", "the same as edit"),
    system("format", 0, "--erase", "erase the whole disk"),
    c("echo", 1, "[-n] [-e] [text ...]", "print text", text::echo),
    c("printf", 1, "<format> [value ...]", "print values in a format, such as '%5d %s\\n'", text::printf),
    c("grep", 1, "[-i] [-v] [-n] [-c] [-l] [-r] [-w] [-x] [-o] [-q] [-E] [-F] [-A n] [-B n] [-C n] <pattern> [file ...]", "find lines that match a pattern", text::grep),
    c("egrep", 1, "<pattern> [file ...]", "the same as grep -E", text::grep),
    c("fgrep", 1, "<text> [file ...]", "the same as grep -F", text::grep),
    c("sed", 1, "[-n] [-E] [-i] <edit> [file ...]", "edit lines: s/old/new/g, 3d, /text/p, 2,5!d, y/ab/xy/, a, i, c, =, q", text::sed),
    c("head", 1, "[-n lines] [-c bytes] [file ...]", "the first lines", text::head),
    c("tail", 1, "[-n lines] [-n +from] [-c bytes] [file ...]", "the last lines", text::tail),
    c("wc", 1, "[-l] [-w] [-c] [-m] [file ...]", "count lines, words and bytes", text::wc),
    c("sort", 1, "[-n] [-r] [-u] [-f] [-h] [-k column] [-t separator] [file ...]", "sort lines", text::sort),
    c("uniq", 1, "[-c] [-d] [-u] [-i] [file ...]", "drop repeated lines", text::uniq),
    c("cut", 1, "-f list [-d separator] | -c list [file ...]", "take columns out of lines", text::cut),
    c("tr", 1, "[-d] [-s] [-c] <set> [set]", "replace or delete characters", text::tr),
    c("rev", 1, "[file ...]", "turn each line around", text::rev),
    c("tac", 1, "[file ...]", "show lines in reverse order", text::tac),
    c("nl", 1, "[file ...]", "number lines", text::nl),
    c("paste", 1, "[-d separator] [-s] <file ...>", "put files next to each other", text::paste),
    c("column", 1, "[-t] [-s separator] [file ...]", "line up columns", text::column),
    c("fold", 1, "[-w width] [-s] [file ...]", "break long lines", text::fold),
    c("seq", 1, "[-s separator] [from] [step] <to>", "count", text::seq),
    c("yes", 1, "[text]", "repeat a text until Ctrl+C", text::yes),
    c("xargs", 1, "[-n count] [-I place] <command ...>", "run a command with words from the input", text::xargs),
    c("shuf", 1, "[-n count] [-e] [file | word ...]", "mix lines", text::shuf),
    c("cmp", 1, "<file> <file>", "find the first difference", text::cmp),
    c("diff", 1, "[-q] <file> <file>", "show the differences between files", text::diff),
    c("git", 1, "<init | status | add | commit | log | show | diff | branch | switch | restore | merge | config> [...]", "keep the history of a folder, as Git does everywhere", crate::git::git),
    c("hexdump", 1, "[-n bytes] [file ...]", "show bytes", text::hexdump),
    c("xxd", 1, "[-l bytes] [file ...]", "the same as hexdump", text::hexdump),
    c("strings", 1, "[-n length] [file ...]", "find text in any file", text::strings),
    c("base64", 1, "[-d] [-w width] [file ...]", "encode or decode base64", text::base64),
    c("sha256sum", 1, "[file ...]", "compute checksums", text::sha256sum),
    c("bc", 1, "[file]", "calculate: echo '2*(3-0.5)' | bc", bc),
    c("expr", 1, "<a> <operator> <b>", "calculate with whole numbers", expr),
    system("ps", 2, "", "list jobs"),
    system("kill", 2, "<id>", "stop a job and free its memory"),
    c("top", 2, "", "watch jobs, processor and memory, until Ctrl+C", top),
    c("free", 2, "[-h]", "show memory use", free),
    system("mem", 2, "", "show memory of the kernel and of AI jobs"),
    c("uptime", 2, "", "time since the start", uptime),
    c("date", 2, "[-d @seconds] [+format]", "show the date, for example: date +%H:%M", date),
    c("cal", 2, "[month] [year]", "show a calendar", cal),
    c("uname", 2, "[-a] [-s] [-n] [-r] [-m]", "name of the system", uname),
    c("hostname", 2, "", "name of this computer", hostname),
    c("whoami", 2, "", "name of the user", whoami),
    c("id", 2, "", "user and groups", id),
    c("neofetch", 2, "", "a picture of the system", neofetch),
    c("lscpu", 2, "", "show the processor", lscpu),
    c("nproc", 2, "", "number of processor cores", nproc),
    system("cpu", 2, "", "show processor features"),
    system("net", 2, "", "show the network, getting an address first"),
    system("team", 2, "[new | join <key> [name] | name <name> | key | leave]", "list the machines of the team, or start, join or leave one (root only)"),
    system("tell", 2, "<name | any | all> <command>", "run a command on other machines of the team; any takes the one with the most time"),
    system("get", 2, "<http://...> [file]", "download a file over the network"),
    system("lspci", 2, "", "list devices"),
    system("lsusb", 2, "", "list USB keyboards and mice"),
    c("lsblk", 2, "", "list disks", lsblk),
    system("dmesg", 2, "", "show recent system messages"),
    system("frames", 2, "", "how long keys and the mouse took to show, and why the late ones did"),
    c("sync", 2, "", "does nothing: every change is on the disk at once", nothing),
    c("sleep", 2, "<seconds>", "wait", sleep),
    system("reboot", 2, "", "restart"),
    system("shutdown", 2, "", "switch off"),
    system("poweroff", 2, "", "the same as shutdown"),
    system("run", 3, "train | infer | bench [n] | hog | spin [--mem 16M] [--cpu 50%] [--prio low|normal|high] [--wait]", "queue an AI job, with --wait show its result"),
    system("chat", 3, "[model.gguf] [--seed n]", "load a language model, by default the first in /models; a seed repeats answers"),
    system("app", 3, "<file.wasm | file.exe | hello> [args] [--mem 16M] [--cpu 50%] [--direct]", "run an app from /apps; what it does to files is held, unless --direct"),
    system("iron", 3, "build | test | run | watch | fix | add | list | inspect | help", "build projects, install and run sandboxed apps; iron help lists it all"),
    system("ask", 3, "<question>", "ask the loaded model, or one that another machine of the team has loaded"),
    system("agent", 3, "<question> | show | share | pause | resume | stop <no>", "start an agent on the loaded model, or change one: agent share 3 4 gives number 3 four shares"),
    system("agents", 3, "[1 to 32]", "list the agents, or measure that many at once"),
    system("su", 2, "[user]", "become another user, exit to come back"),
    system("passwd", 2, "[user]", "set a password"),
    system("useradd", 2, "<name>", "add a user with a private home folder (root only)"),
    system("userdel", 2, "<name>", "remove a user, keeping their files (root only)"),
    system("users", 2, "", "list the users"),
    c("help", 4, "[command]", "this list, or help for one command", help),
    c("man", 4, "<command>", "help for one command", help),
    c("which", 4, "<name ...>", "what a name stands for", which),
    c("type", 4, "<name ...>", "the same as which", which),
    c("history", 4, "[-c] [count]", "earlier commands", history),
    c("alias", 4, "[name=command ...]", "give a command another name", alias),
    c("unalias", 4, "<name ...>", "remove an alias", unalias),
    c("export", 4, "[name=value ...]", "set variables", export),
    c("set", 4, "", "list variables", env),
    c("env", 4, "", "list variables", env),
    c("unset", 4, "<name ...>", "remove variables or functions", unset),
    c("read", 4, "<name ...>", "read a line of the input into variables", read),
    c("test", 4, "[-e | -f | -d | -s] <path>, <a> = <b>, <a> -lt <b>", "check files, texts and numbers", files::test),
    c("[", 4, "... ]", "the same as test", files::test),
    c("source", 4, "<file> [argument ...]", "run a script", source),
    c(".", 4, "<file>", "the same as source", source),
    c("sh", 4, "<file> | -c <text>", "run a script", sh),
    c("time", 4, "<command ...>", "measure how long a command takes", time),
    c("watch", 4, "[-n seconds] <command ...>", "repeat a command until Ctrl+C", watch),
    c("clear", 4, "", "empty the window", clear),
    c("shift", 4, "[count]", "drop the first arguments of a script", shift),
    c("break", 4, "[levels]", "leave a loop", leave),
    c("continue", 4, "[levels]", "go to the next round of a loop", leave),
    c("return", 4, "[status]", "leave a function", leave),
    c("exit", 4, "[status]", "end a script, or close the terminal", leave),
    c("logout", 4, "", "the same as exit", leave),
    c("true", 4, "", "succeed", nothing),
    c(":", 4, "", "the same as true", nothing),
    c("false", 4, "", "fail", |_, _| Ok(1)),
    system("theme", 4, "dark|light|contrast", "the colours of the desktop"),
    c("keys", 4, "", "the keys of the desktop and the editor", keys),
    system("open", 4, "<app>", "open an app, for example: open music"),
];

pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// Number of changes between two words, as far as that matters here.
fn distance(a: &str, b: &str) -> usize {
    let b = b.as_bytes();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut left_above = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let above = row[j + 1];
            row[j + 1] = (left_above + (x != b[j]) as usize).min(above + 1).min(row[j] + 1);
            left_above = above;
        }
    }
    row[b.len()]
}

/// Why a command does not exist.
pub fn unknown(name: &str) -> String {
    let reason = match name {
        "ping" | "curl" | "wget" | "ssh" | "scp" | "ftp" | "nc" | "ip" | "ifconfig" | "netstat" | "dig" | "rsync" => {
            "needs a network, and IronMind has no network driver yet"
        }
        "sudo" | "doas" => "IronMind has su instead: su, then the command, then exit",
        "adduser" => "try: useradd <name>",
        "umask" => "new files are always readable by everyone, use chmod to close them",
        "apt" | "apt-get" | "pacman" | "dnf" | "yum" | "snap" | "pip" | "npm" | "cargo" | "rustc" | "gcc" | "make" | "python"
        | "python3" | "node" | "perl" | "git" | "docker" | "bash" | "zsh" | "systemctl" => {
            "IronMind cannot run programs made for Linux yet"
        }
        "ln" => "the IronMind file system has no links",
        "awk" => "not available yet, try cut, grep or sed",
        "vim" | "emacs" => "try: edit <file>",
        "htop" => "try: top",
        "tar" | "gzip" | "zip" | "unzip" => "not available yet",
        _ => "",
    };
    if !reason.is_empty() {
        return reason.into();
    }
    // Two swapped letters are one mistake.
    let swapped = |c: &Command| {
        let (a, b) = (c.name.as_bytes(), name.as_bytes());
        let twins = |i: &usize| a[*i] == b[i + 1] && a[i + 1] == b[*i] && a[*i] != b[*i] && a[i + 2..] == b[i + 2..];
        (a.len() == b.len() && (0..a.len().saturating_sub(1)).any(|i| a[..i] == b[..i] && twins(&i))) as usize
    };
    let near = COMMANDS.iter().map(|c| (distance(name, c.name) - swapped(c), c.name)).min();
    match near {
        Some((d, near)) if d == 1 && name.len() > 2 || d == 2 && name.len() > 4 => {
            format!("command not found, did you mean '{near}'?")
        }
        _ => "command not found, see: help".into(),
    }
}

/// Help for one command.
pub fn describe(run: &mut Run, c: &Command) -> Res {
    say!(run, "{} - {}\nusage: {} {}", run.tint("1;36", c.name), c.about, c.name, c.usage);
    Ok(0)
}

const LANGUAGE: &str = "\
a | b        give the output of a to b     a > file    write it to a file
a ; b        one after the other           a >> file   add it to a file
a && b       b only if a succeeds          a < file    read from a file
a || b       b only if a fails             2> file     errors to a file
$name $(cmd) $((1+2)) ${name:-default}     *.txt {a,b} ~ 'text' \"text\"
if, for, while, until, functions, scripts, aliases";

fn help(run: &mut Run, args: &[String]) -> Res {
    if let Some(name) = args.get(1) {
        let c = find(name).ok_or_else(|| format!("{name}: {}", unknown(name)))?;
        return describe(run, c);
    }
    for (i, group) in GROUPS.iter().enumerate() {
        say!(run, "{}", run.tint("1;33", group));
        let names: Vec<(String, String)> = COMMANDS
            .iter()
            .filter(|c| c.group == i)
            .map(|c| (c.name.into(), run.tint("36", c.name)))
            .collect();
        columns(run, &names)?;
    }
    say!(run, "{}", run.tint("1;33", "Language"));
    say!(run, "{LANGUAGE}");
    say!(run, "{} explains one command. Ctrl+C stops it.", run.tint("36", "help <command>"));
    Ok(0)
}

fn which(run: &mut Run, args: &[String]) -> Res {
    let mut status = 0;
    for name in &args[1..] {
        if let Some(text) = run.sh.aliases.get(name) {
            let line = format!("{name} is an alias for: {text}");
            say!(run, "{line}");
        } else if run.sh.functions.contains_key(name) {
            say!(run, "{name} is a function");
        } else if let Some(c) = find(name) {
            say!(run, "{name} is built in: {}", c.about);
        } else {
            run.complain(&args[0], &format!("{name}: {}", unknown(name)));
            status = 1;
        }
    }
    Ok(status)
}

// ---- System

fn bc(run: &mut Run, args: &[String]) -> Res {
    for (_, data) in run.inputs("bc", &args[1..])? {
        for line in String::from_utf8_lossy(&data).lines().filter(|l| !l.trim().is_empty()) {
            let plain: String = line.chars().filter(|c| !c.is_whitespace()).collect();
            let v = math::evaluate(&plain).ok_or_else(|| format!("'{line}' is not a calculation"))?;
            say!(run, "{}", math::show(v));
        }
    }
    Ok(0)
}

fn expr(run: &mut Run, args: &[String]) -> Res {
    // `=` is also allowed to compare texts.
    if let [_, a, op, b] = args {
        if (op == "=" || op == "!=") && (a.parse::<i64>().is_err() || b.parse::<i64>().is_err()) {
            let same = (a == b) == (op == "=");
            say!(run, "{}", same as i32);
            return Ok(!same as i32);
        }
    }
    let text = args[1..].iter().map(|a| if a == "=" { "==" } else { a }).collect::<Vec<_>>().join(" ");
    let v = math::whole(&text, &|_| 0)?;
    say!(run, "{v}");
    Ok((v == 0) as i32)
}

/// Days, hours, minutes and seconds.
fn spoken(total: u64) -> String {
    let (d, h, m, s) = (total / 86400, total / 3600 % 24, total / 60 % 60, total % 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{s} s"),
        (0, 0, m) => format!("{m} min {s} s"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, m) => format!("{d} d {h} h {m} min"),
    }
}

fn uptime(run: &mut Run, _: &[String]) -> Res {
    let (up, t, f) = (run.os.micros(), date_of(run.os.time()), run.os.facts());
    say!(run, "{:02}:{:02}:{:02} up {}.{:03} s ({}), {} jobs, load {}%", t.hour, t.minute, t.second, up / 1_000_000, up / 1000 % 1000, spoken(up / 1_000_000), f.jobs, f.load);
    Ok(0)
}

fn free(run: &mut Run, args: &[String]) -> Res {
    run.options(args, "hmk")?;
    let f = run.os.facts();
    say!(run, "{:<10}{:>8}{:>8}{:>8}", "", "total", "used", "free");
    for (name, used, size) in [("Kernel:", f.kernel_used, f.kernel_size), ("AI jobs:", f.pool_used, f.pool_size)] {
        say!(run, "{name:<10}{:>8}{:>8}{:>8}", human(size as u64), human(used as u64), human((size - used) as u64));
    }
    Ok(0)
}

fn meter(run: &Run, percent: usize) -> String {
    let full = percent.min(100) / 5;
    let code = if percent > 80 { "31" } else { "32" };
    format!("[{}{}]{percent:>4}%", run.tint(code, &"|".repeat(full)), " ".repeat(20 - full))
}

fn top(run: &mut Run, _: &[String]) -> Res {
    loop {
        let f = run.os.facts();
        let up = run.os.micros() / 1_000_000;
        let jobs = run.os.system(&["ps".into()]).unwrap_or(Ok(String::new()))?;
        if !run.piped() && run.sh.color {
            run.emit(b"\x1b[2J")?;
        }
        say!(run, "up {}, {} jobs, {} cores at {} MHz", spoken(up), f.jobs, f.cores, f.mhz);
        say!(run, "CPU since start {}", meter(run, f.load as usize));
        say!(run, "Kernel memory   {}", meter(run, f.kernel_used * 100 / f.kernel_size.max(1)));
        say!(run, "AI job memory   {}\n", meter(run, f.pool_used * 100 / f.pool_size.max(1)));
        run.emit(jobs.as_bytes())?;
        // Only a window can be drawn again and again.
        if run.piped() || !run.sh.color {
            return Ok(0);
        }
        run.flush();
        run.os.sleep(1000);
        run.check()?;
    }
}

fn watch(run: &mut Run, args: &[String]) -> Res {
    let (mut list, mut seconds) = (&args[1..], 2.0);
    if let [flag, n, rest @ ..] = list {
        if flag == "-n" {
            seconds = n.parse::<f64>().ok().filter(|n| *n >= 0.1).ok_or("-n needs a number of seconds")?;
            list = rest;
        }
    }
    if list.is_empty() {
        return Err("give it a command".into());
    }
    if run.piped() {
        return Err("this cannot go into a pipe or file".into());
    }
    let title = list.join(" ");
    loop {
        if run.sh.color {
            run.emit(b"\x1b[2J")?;
        }
        say!(run, "{}", run.tint("1;33", &format!("every {seconds} s: {title}\n")));
        run.command(list);
        run.flush();
        run.os.sleep((seconds * 1000.0) as u64);
        run.check()?;
    }
}

fn date(run: &mut Run, args: &[String]) -> Res {
    let mut now = run.os.time();
    let mut format = None;
    let mut list = args[1..].iter();
    while let Some(a) = list.next() {
        match a.strip_prefix('+') {
            Some(f) => format = Some(f.to_string()),
            None if a == "-d" => {
                let v = list.next().and_then(|v| v.strip_prefix('@')?.parse().ok());
                now = v.filter(|v| *v < 1 << 40).ok_or("-d takes seconds since 1970, like -d @0")?;
            }
            None if a == "-u" => {}
            None => return Err(format!("'{a}' is not known here, see: help date")),
        }
    }
    let t = date_of(now);
    let text = strftime(&format.unwrap_or("%a %d %b %Y %H:%M:%S".into()), &t, now)?;
    say!(run, "{text}");
    Ok(0)
}

fn strftime(format: &str, t: &Date, now: u64) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = format.chars();
    let month = MONTHS[t.month as usize - 1];
    let day = DAYS[t.weekday];
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let kind = chars.next().unwrap_or('%');
        out += &match kind {
            'Y' => format!("{:04}", t.year),
            'y' => format!("{:02}", t.year % 100),
            'm' => format!("{:02}", t.month),
            'd' => format!("{:02}", t.day),
            'e' => format!("{:>2}", t.day),
            'H' => format!("{:02}", t.hour),
            'I' => format!("{:02}", (t.hour + 11) % 12 + 1),
            'p' => if t.hour < 12 { "AM" } else { "PM" }.into(),
            'M' => format!("{:02}", t.minute),
            'S' => format!("{:02}", t.second),
            'F' => format!("{:04}-{:02}-{:02}", t.year, t.month, t.day),
            'T' => format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second),
            'R' => format!("{:02}:{:02}", t.hour, t.minute),
            'A' => day.into(),
            'a' => day[..3].into(),
            'B' => month.into(),
            'b' => month[..3].into(),
            'u' => ((t.weekday + 6) % 7 + 1).to_string(),
            'j' => format!("{:03}", (now - seconds(t.year, 1, 1, 0)) / 86400 + 1),
            's' => now.to_string(),
            'n' => "\n".into(),
            '%' => "%".into(),
            k => return Err(format!("'%{k}' is not known here")),
        };
    }
    Ok(out)
}

fn cal(run: &mut Run, args: &[String]) -> Res {
    let now = run.os.time();
    let today = date_of(now);
    let number = |s: &String| s.parse::<u64>().map_err(|_| format!("'{s}' is not a number"));
    let (month, year) = match args {
        [_] => (today.month, today.year),
        [_, m] => (number(m)?, today.year),
        [_, m, y] => (number(m)?, number(y)?),
        _ => return Err("give it a month and a year".into()),
    };
    if !(1..=12).contains(&month) || !(1970..=9999).contains(&year) {
        return Err("the month is 1 to 12, and the year 1970 or later".into());
    }
    let start = seconds(year, month, 1, 0);
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    let days = (seconds(next_year, next_month, 1, 0) - start) / 86400;
    let title = format!("{} {year}", MONTHS[month as usize - 1]);
    say!(run, "{}", run.tint("1;36", &format!("{title:^20}")));
    say!(run, "Su Mo Tu We Th Fr Sa");
    let mut line = "   ".repeat(date_of(start).weekday);
    for d in 1..=days {
        let here = (year, month, d) == (today.year, today.month, today.day);
        let text = format!("{d:>2}");
        line += &if here { run.tint("7", &text) } else { text };
        if (date_of(start).weekday as u64 + d) % 7 == 0 || d == days {
            say!(run, "{}", line);
            line.clear();
        } else {
            line.push(' ');
        }
    }
    Ok(0)
}

const VERSION: &str = "0.6";

fn uname(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "asnrmvo")?;
    let host = host(run);
    let parts = [('s', "IronMind"), ('n', host.as_str()), ('r', VERSION), ('m', "x86_64")];
    let shown: Vec<&str> =
        parts.iter().filter(|(c, _)| o.has('a') || o.has(*c) || args.len() == 1 && *c == 's').map(|p| p.1).collect();
    say!(run, "{}", if shown.is_empty() { "IronMind".into() } else { shown.join(" ") });
    Ok(0)
}

/// This computer's name: that in its team, if it is in one.
fn host(run: &Run) -> String {
    run.sh.vars.get("HOSTNAME").cloned().unwrap_or_else(|| "ironmind".into())
}

fn hostname(run: &mut Run, _: &[String]) -> Res {
    say!(run, "{}", host(run));
    Ok(0)
}
fn whoami(run: &mut Run, _: &[String]) -> Res {
    let name = run.var("USER").unwrap_or_default();
    say!(run, "{name}");
    Ok(0)
}
fn id(run: &mut Run, _: &[String]) -> Res {
    let (name, uid) = (run.var("USER").unwrap_or_default(), run.var("UID").unwrap_or_default());
    say!(run, "uid={uid}({name}) gid={uid}({name}) groups={uid}({name})");
    Ok(0)
}
fn nothing(_: &mut Run, _: &[String]) -> Res {
    Ok(0)
}

fn nproc(run: &mut Run, _: &[String]) -> Res {
    let n = run.os.facts().cores;
    say!(run, "{n}");
    Ok(0)
}

fn lscpu(run: &mut Run, _: &[String]) -> Res {
    let f = run.os.facts();
    say!(run, "Architecture:  x86_64\nModel name:    {}\nCPU(s):        {}\nCPU MHz:       {}\nVector math:   {}", f.cpu, f.cores, f.mhz, f.vectors);
    Ok(0)
}

fn lsblk(run: &mut Run, _: &[String]) -> Res {
    let (_, total) = run.os.usage()?;
    say!(run, "NAME     SIZE  TYPE  MOUNTPOINT\nnvme0n1 {:>5}  disk  /", human(total));
    Ok(0)
}

/// A gear, for `neofetch`.
/// The IronMind logo: a hexagonal core with a signal through it.
const GEAR: [&str; 12] = [
    "          ####          ",
    "      ############      ",
    "  ####################  ",
    "#######          #######",
    "######            ######",
    "######  ========  ######",
    "######            ######",
    "#######          #######",
    "  ####################  ",
    "      ############      ",
    "          ####          ",
    "                        ",
];

fn neofetch(run: &mut Run, _: &[String]) -> Res {
    let f = run.os.facts();
    let up = run.os.micros() / 1_000_000;
    let disk = match run.os.usage() {
        Ok((used, total)) => format!("{} of {}", human(used), human(total)),
        Err(_) => "none".into(),
    };
    let memory = |used: usize, size: usize| format!("{} of {}", human(used as u64), human(size as u64));
    let rows = [
        ("OS", format!("IronMind {VERSION} x86_64")),
        ("Kernel", "its own, written in Rust".into()),
        ("Author", "Youssef A. Mehanna".into()),
        ("Uptime", spoken(up)),
        ("Shell", format!("{} commands built in", COMMANDS.len())),
        ("CPU", f.cpu.clone()),
        ("Cores", format!("{} at {} MHz, {}", f.cores, f.mhz, f.vectors)),
        ("AI memory", memory(f.pool_used, f.pool_size)),
        ("Kernel memory", memory(f.kernel_used, f.kernel_size)),
        ("Disk", disk),
    ];
    for (i, gear) in GEAR.iter().enumerate() {
        // From orange to purple.
        let code = format!("38;5;{}", [214, 214, 208, 208, 202, 202, 203, 204, 205, 170, 135, 99][i]);
        let side = match i {
            0 => format!("{}@{}", run.tint("1;36", "root"), run.tint("1;36", &host(run))),
            1 => "-----------".into(),
            11 => (0..8).map(|c| run.tint(&format!("4{c}"), "  ")).collect(),
            i => rows.get(i - 2).map_or(String::new(), |(name, value)| format!("{}: {value}", run.tint("1;33", name))),
        };
        say!(run, "{}   {side}", run.tint(&code, &format!("{gear:<24}")));
    }
    Ok(0)
}

fn sleep(run: &mut Run, args: &[String]) -> Res {
    let text = args.get(1).ok_or("give it a number of seconds")?;
    let (number, unit) = match text.strip_suffix(['s', 'm', 'h']) {
        Some(n) if text.ends_with('m') => (n, 60.0),
        Some(n) if text.ends_with('h') => (n, 3600.0),
        Some(n) => (n, 1.0),
        None => (text.as_str(), 1.0),
    };
    let wrong = || format!("'{text}' is not a number of seconds");
    let seconds = number.parse::<f64>().ok().filter(|n| (0.0..1e9).contains(n)).ok_or_else(wrong)?;
    run.flush();
    run.os.sleep((seconds * unit * 1000.0) as u64);
    run.check()?;
    Ok(0)
}

// ---- Shell

fn history(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "c")?;
    if o.has('c') {
        run.sh.history.clear();
        return Ok(0);
    }
    let count = o.rest.first().map_or(Ok(usize::MAX), |n| n.parse().map_err(|_| "give it a number"))?;
    let all = run.sh.history.len();
    for i in all.saturating_sub(count)..all {
        say!(run, "{:>5}  {}", i + 1, run.sh.history[i]);
    }
    Ok(0)
}

fn alias(run: &mut Run, args: &[String]) -> Res {
    if args.len() == 1 {
        for (name, text) in run.sh.aliases.clone() {
            say!(run, "alias {name}='{text}'");
        }
    }
    for a in &args[1..] {
        match a.split_once('=') {
            Some((name, text)) => {
                if name.is_empty() || run.sh.aliases.len() > 200 || text.len() > MAX_VALUE {
                    return Err("that alias is not possible".into());
                }
                run.sh.aliases.insert(name.into(), text.into());
            }
            None => {
                let text = run.sh.aliases.get(a).cloned().ok_or_else(|| format!("{a}: there is no such alias"))?;
                say!(run, "alias {a}='{text}'");
            }
        }
    }
    Ok(0)
}

fn unalias(run: &mut Run, args: &[String]) -> Res {
    for a in &args[1..] {
        run.sh.aliases.remove(a).ok_or_else(|| format!("{a}: there is no such alias"))?;
    }
    Ok(0)
}

fn export(run: &mut Run, args: &[String]) -> Res {
    if args.len() == 1 {
        return env(run, args);
    }
    for a in &args[1..] {
        if let Some((name, value)) = a.split_once('=') {
            if !crate::parse::is_name(name) {
                return Err(format!("'{name}' is not a name"));
            }
            run.set_var(name, value.into())?;
        }
    }
    Ok(0)
}

fn env(run: &mut Run, _: &[String]) -> Res {
    for (name, value) in run.sh.vars.clone() {
        say!(run, "{name}={value}");
    }
    say!(run, "PWD={}", run.sh.folder);
    Ok(0)
}

fn unset(run: &mut Run, args: &[String]) -> Res {
    for a in &args[1..] {
        run.sh.vars.remove(a);
        run.sh.functions.remove(a);
    }
    Ok(0)
}

fn read(run: &mut Run, args: &[String]) -> Res {
    let names: Vec<&String> = args[1..].iter().filter(|a| !a.starts_with('-')).collect();
    let (data, at) = run.sh.input.as_mut().ok_or("there is no input: use a pipe or '<'")?;
    let rest = &data[*at..];
    if rest.is_empty() {
        return Ok(1);
    }
    let end = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
    let line = String::from_utf8_lossy(&rest[..end]).into_owned();
    *at = (*at + end + 1).min(data.len());
    let mut left = line.trim();
    for (i, name) in names.iter().enumerate() {
        let (word, after) = match left.split_once(char::is_whitespace) {
            Some((a, b)) if i + 1 < names.len() => (a, b.trim_start()),
            _ => (left, ""),
        };
        run.set_var(name, word.into())?;
        left = after;
    }
    Ok(0)
}

fn source(run: &mut Run, args: &[String]) -> Res {
    if args.len() < 2 {
        return Err("give it a script".into());
    }
    run.script(&args[1..]);
    Ok(run.sh.status)
}

fn sh(run: &mut Run, args: &[String]) -> Res {
    match args {
        [_, flag, text, ..] if flag == "-c" => {
            let node = crate::parse::parse(text).map_err(|e| match e {
                crate::parse::Error::Unfinished => "the command is not complete".into(),
                crate::parse::Error::Wrong(e) => e,
            })?;
            run.apart(&node);
        }
        [_, rest @ ..] if !rest.is_empty() => run.separately(|run| run.script(rest)),
        _ => return Err("give it a script".into()),
    }
    Ok(run.sh.status)
}

fn time(run: &mut Run, args: &[String]) -> Res {
    if args.len() < 2 {
        return Err("give it a command".into());
    }
    let start = run.os.micros();
    run.command(&args[1..]);
    let us = run.os.micros() - start;
    let (status, text) = (run.sh.status, format!("{}.{:03} ms", us / 1000, us % 1000));
    run.flush();
    let text = run.tint("33", &text);
    run.note(&text);
    Ok(status)
}

fn clear(run: &mut Run, _: &[String]) -> Res {
    run.emit(b"\x1b[2J\x1b[H")?;
    Ok(0)
}

fn shift(run: &mut Run, args: &[String]) -> Res {
    let n = args.get(1).map_or(Ok(1), |n| n.parse::<usize>().map_err(|_| "give it a number"))?;
    if n >= run.sh.args.len() {
        return Ok(1);
    }
    run.sh.args.drain(1..=n);
    Ok(0)
}

/// `break`, `continue`, `return` and `exit`.
fn leave(run: &mut Run, args: &[String]) -> Res {
    let number = args.get(1).map(|n| n.parse::<i32>().map_err(|_| "give it a number")).transpose()?;
    let levels = number.unwrap_or(1).max(1) as u32;
    let status = run.sh.status;
    run.sh.flow = match args[0].as_str() {
        "break" => Flow::Break(levels),
        "continue" => Flow::Continue(levels),
        "return" => Flow::Return,
        _ => Flow::Exit,
    };
    Ok(match run.sh.flow {
        Flow::Break(_) | Flow::Continue(_) => 0,
        _ => number.unwrap_or(status),
    })
}

const KEYS: &str = "\
The Windows key, or Caps Lock held down, with:
  Enter terminal    E editor      D files       R held changes
  A agents          C chat        T team        B builds
  /       these keys
  Space   windows share the screen, or float
  arrows  go to the window on that side, or put a floating one there
  Shift and arrows    windows change places
  - =     a smaller or larger part for the first window
  1 to 9  go to a workspace, with Shift take the window along
  F full  M hide  Q close  L another theme
Alone it opens the launcher. There, > runs a command, ? asks the model,
@name sends a command to a machine, and a path opens the editor.

In the editor, Ctrl with:
  S save  Z undo  Y again  A all  X cut  C copy  V paste
  F find  H replace  D the same word again  / comment
  P open any file  Space let the model finish the line
  PageUp PageDown other files  W close the file
";

fn keys(run: &mut Run, _: &[String]) -> Res {
    say!(run, "{}", KEYS.trim_end());
    Ok(0)
}
