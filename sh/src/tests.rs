use crate::*;
use std::collections::BTreeMap as Map;

/// A computer in memory. Folders are `None`.
#[derive(Default)]
struct Fake {
    files: Map<String, Option<Vec<u8>>>,
    screen: Vec<u8>,
    asked: Vec<String>,
    slept: u64,
    now: u64,
    /// Press Ctrl+C after this many checks.
    patience: Option<u64>,
    checks: u64,
    /// Answer `walk` in one go, the way the kernel does.
    fast: bool,
    /// Changes can be held: number, name, files before and with them.
    holds: bool,
    held: Vec<(u32, String, Files, Files)>,
    /// The one that is worked in. Then `files` is its last field, and the other way round.
    inside: bool,
}

type Files = Map<String, Option<Vec<u8>>>;

impl Os for Fake {
    fn list(&mut self, path: &str) -> Result<Vec<Item>, String> {
        if path != "/" && self.files.get(path) != Some(&None) {
            return Err("no such file or folder".into());
        }
        let start = if path == "/" { "/".into() } else { path.to_string() + "/" };
        let inside = |p: &String| p.strip_prefix(&start).filter(|n| !n.contains('/')).map(String::from);
        let item = |(p, f): (&String, &Option<Vec<u8>>)| {
            Some(Item { name: inside(p)?, dir: f.is_none(), size: f.as_ref().map_or(0, |d| d.len() as u64), ..Default::default() })
        };
        Ok(self.files.iter().filter_map(item).collect())
    }
    fn info(&mut self, path: &str) -> Result<Item, String> {
        assert!(path.starts_with('/') && !path.contains("//"), "{path}");
        if path == "/" {
            return Ok(Item { name: "/".into(), dir: true, ..Default::default() });
        }
        let f = self.files.get(path).ok_or("no such file or folder")?;
        let name = path.rsplit('/').next().unwrap().into();
        Ok(Item { name, dir: f.is_none(), size: f.as_ref().map_or(0, |d| d.len() as u64), ..Default::default() })
    }
    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let data = self.files.get(path).ok_or("no such file or folder")?.clone().ok_or("that is a folder")?;
        if data.len() > limit { Err("the file is too large for this".into()) } else { Ok(data) }
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let (parent, _) = path.rsplit_once('/').unwrap();
        if !parent.is_empty() && self.files.get(parent) != Some(&None) {
            return Err("the parent folder does not exist".into());
        }
        self.files.insert(path.into(), Some(data.into()));
        Ok(())
    }
    fn make_dir(&mut self, path: &str) -> Result<(), String> {
        if self.files.contains_key(path) || path == "/" {
            return Err("that name is already in use".into());
        }
        self.write(path, b"")?;
        self.files.insert(path.into(), None);
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        if self.info(path)?.dir && !self.list(path)?.is_empty() {
            return Err("the folder is not empty".into());
        }
        self.files.remove(path);
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let moving: Vec<String> =
            self.files.keys().filter(|p| *p == from || p.starts_with(&(from.to_string() + "/"))).cloned().collect();
        for p in moving {
            let f = self.files.remove(&p).unwrap();
            self.files.insert(to.to_string() + &p[from.len()..], f);
        }
        Ok(())
    }
    fn usage(&mut self) -> Result<(u64, u64), String> {
        Ok((1 << 20, 1 << 30))
    }
    fn hold(&mut self, name: &str) -> Result<u32, String> {
        if !self.holds || self.inside {
            return Err("changes are held already".into());
        }
        let id = self.held.last().map_or(1, |h| h.0 + 1);
        self.held.push((id, name.into(), self.files.clone(), self.files.clone()));
        self.inside = true;
        Ok(id)
    }
    fn release(&mut self) {
        assert!(core::mem::take(&mut self.inside));
        core::mem::swap(&mut self.files, &mut self.held.last_mut().unwrap().3);
    }
    fn held(&mut self) -> Result<Vec<Held>, String> {
        let ids: Vec<_> = self.held.iter().map(|h| (h.0, h.1.clone())).collect();
        ids.into_iter().map(|(id, name)| Ok(Held { id, name, owner: "root".into(), changes: self.changes(id)?.len() })).collect()
    }
    fn changes(&mut self, id: u32) -> Result<Vec<Changed>, String> {
        let h = self.held.iter().find(|h| h.0 == id).ok_or("there are no such held changes")?;
        let item = |f: Option<&Option<Vec<u8>>>| f.map(|f| Item { dir: f.is_none(), size: f.as_ref().map_or(0, |d| d.len() as u64), ..Default::default() });
        let paths: std::collections::BTreeSet<_> = h.2.keys().chain(h.3.keys()).collect();
        let differ = paths.into_iter().filter(|p| h.2.get(*p) != h.3.get(*p));
        Ok(differ.map(|p| Changed { path: p.clone(), before: item(h.2.get(p)), after: item(h.3.get(p)) }).collect())
    }
    fn read_held(&mut self, id: u32, before: bool, path: &str, _: usize) -> Result<Vec<u8>, String> {
        let h = self.held.iter().find(|h| h.0 == id).unwrap();
        Ok(if before { &h.2 } else { &h.3 }[path].clone().unwrap())
    }
    fn accept(&mut self, id: u32) -> Result<usize, String> {
        let n = self.changes(id)?.len();
        let i = self.held.iter().position(|h| h.0 == id).unwrap();
        self.files = self.held.remove(i).3;
        Ok(n)
    }
    fn discard(&mut self, id: u32, path: Option<&str>) -> Result<(), String> {
        self.changes(id)?;
        let i = self.held.iter().position(|h| h.0 == id).unwrap();
        match path {
            None => drop(self.held.remove(i)),
            Some(p) => {
                let old = self.held[i].2.get(p).cloned();
                match old {
                    Some(f) => self.held[i].3.insert(p.into(), f),
                    None => self.held[i].3.remove(p),
                };
            }
        }
        Ok(())
    }
    fn time(&mut self) -> u64 {
        time::seconds(2026, 12, 16, 20 * 3600 + 5 * 60 + 9)
    }
    fn micros(&mut self) -> u64 {
        self.now += 1500;
        self.now
    }
    fn sleep(&mut self, ms: u64) {
        self.slept += ms;
    }
    fn interrupted(&mut self) -> bool {
        self.checks += 1;
        self.patience.is_some_and(|p| self.checks > p)
    }
    fn put(&mut self, bytes: &[u8]) {
        self.screen.extend_from_slice(bytes);
    }
    fn facts(&mut self) -> Facts {
        Facts { cpu: "Test CPU".into(), mhz: 3000, cores: 8, vectors: "AVX2", pool_size: 1 << 30, kernel_size: 1 << 25, ..Facts::default() }
    }
    fn walk(&mut self, folder: &str) -> Option<Result<Vec<(String, Item)>, String>> {
        if !self.fast {
            return None;
        }
        // Like the kernel: only folders have a tree under them.
        if folder != "/" && self.files.get(folder) != Some(&None) {
            return Some(Err("the parent folder does not exist".into()));
        }
        let start = folder.trim_end_matches('/').to_string() + "/";
        // Sorted the way a file table is: by the whole path.
        let all = self.files.keys().filter(|p| p.starts_with(&start)).cloned().collect::<Vec<_>>();
        Some(Ok(all.into_iter().map(|p| { let i = self.info(&p).unwrap(); (p, i) }).collect()))
    }
    fn system(&mut self, args: &[String]) -> Option<Result<String, String>> {
        self.asked.push(args.join(" "));
        match args[0].as_str() {
            "kill" => Some(Err("no such job".into())),
            "dmesg" => None,
            _ => Some(Ok("done\n".into())),
        }
    }
}

struct Computer {
    shell: Shell,
    os: Fake,
}

impl Computer {
    fn new() -> Self {
        let mut c = Computer { shell: Shell::new(false), os: Fake::default() };
        for (path, text) in [
            ("/docs", None),
            ("/docs/a.txt", Some("one\ntwo\nthree\n")),
            ("/docs/b.txt", Some("2 pears\n10 apples\n1 fig\n")),
            ("/docs/deep", None),
            ("/docs/deep/c.rs", Some("fn main() {\n    two();\n}\n")),
            ("/models", None),
            ("/my file", Some("spaces\n")),
        ] {
            c.os.files.insert(path.into(), text.map(|t| t.as_bytes().to_vec()));
        }
        c
    }

    /// Run lines and return what appears.
    fn run(&mut self, text: &str) -> String {
        for line in text.split('\n') {
            self.shell.line(line, &mut self.os);
        }
        assert!(self.shell.depth == 0 && !self.shell.captured && self.shell.out.is_empty());
        String::from_utf8_lossy(&core::mem::take(&mut self.os.screen)).into_owned()
    }
}

/// Each command on a fresh computer, with what it should print.
fn check(list: &[(&str, &str)]) {
    for (command, want) in list {
        assert_eq!(Computer::new().run(command), *want, "{command}");
    }
}

#[test]
fn moving_around() {
    check(&[
        ("pwd", "/\n"),
        ("cd docs/deep; pwd; cd ..; pwd; cd -; cd; pwd", "/docs/deep\n/docs\n/docs/deep\n/\n"),
        ("cd nowhere", "cd: nowhere: no such file or folder\n"),
        ("cd docs/a.txt", "cd: docs/a.txt: that is not a folder\n"),
        ("cd ../../..; pwd", "/\n"),
        ("cd docs && ls", "a.txt  b.txt  deep/\n"),
        ("ls docs | cat", "a.txt\nb.txt\ndeep\n"),
        ("ls -l docs", "file  14  a.txt\nfile  24  b.txt\ndir    -  deep/\n"),
        ("ls *.txt docs/*.txt", "ls: *.txt: no such file or folder\ndocs/a.txt  docs/b.txt\n"),
        ("ls -d docs; ll my*", "docs/\nfile  7  my file\n"),
        ("ls -R docs", "docs:\na.txt  b.txt  deep/\n\ndocs/deep:\nc.rs\n"),
        ("tree docs", "docs\n\u{251c}\u{2500}\u{2500} a.txt\n\u{251c}\u{2500}\u{2500} b.txt\n\u{2514}\u{2500}\u{2500} deep/\n    \u{2514}\u{2500}\u{2500} c.rs\n\n1 folders, 3 files\n"),
        ("basename /a/b.txt .txt; dirname /a/b.txt; dirname x; realpath docs/../docs", "b\n/a\n.\n/docs\n"),
    ]);
}

#[test]
fn changing_files() {
    check(&[
        ("mkdir -p x/y/z && touch x/y/f && find x", "x\nx/y\nx/y/f\nx/y/z\n"),
        ("mkdir docs", "mkdir: docs: that name is already in use\n"),
        ("rm docs", "rm: docs: the folder is not empty\n"),
        ("rm -r docs; ls", "models/  my file\n"),
        ("rm nothing; rm -f nothing; echo $?", "rm: nothing: no such file or folder\n0\n"),
        ("rm -rf /", "rm: that is the whole disk. To erase it: format --erase\n"),
        ("cd docs/deep; rm -r /docs; pwd", "/\n"),
        ("cp docs/a.txt new; cat new", "one\ntwo\nthree\n"),
        ("cp docs new", "cp: docs: that is a folder, use: cp -r\n"),
        ("cp -r docs new; find new -type f", "new/a.txt\nnew/b.txt\nnew/deep/c.rs\n"),
        ("cp -r docs models; ls models", "docs/\n"),
        ("cp -r docs docs/deep", "cp: docs: cannot copy it into itself\n"),
        ("mv docs/a.txt models; ls models docs", "models:\na.txt\n\ndocs:\nb.txt  deep/\n"),
        ("mv docs/a.txt docs/b.txt; cat docs/b.txt", "one\ntwo\nthree\n"),
        ("mv docs papers; cat papers/deep/c.rs | head -1", "fn main() {\n"),
        ("echo hi > f; echo there >> f; cat f; wc -c f", "hi\nthere\n9 f\n"),
        ("echo hi > docs", "shell: docs: that is a folder\n"),
        ("echo hi > no/f", "shell: no/f: the parent folder does not exist\n"),
        ("write f a  b; cat -n f", "     1  a b\n"),
        ("echo x | tee a b; cat a b", "x\nx\nx\n"),
        ("du -s docs; du -h docs/deep; df", "1       docs\n25      docs/deep\nFilesystem      Size    Used    Free  Use%  Mounted on\nironmindfs      1.0G    1.0M   1023M    1%  /\n"),
        ("rmdir models docs", "rmdir: docs: the folder is not empty\n"),
        ("file docs 'my file'", "docs: folder\nmy file: ASCII text\n"),
    ]);
}

#[test]
fn searching() {
    check(&[
        ("grep o docs/a.txt", "one\ntwo\n"),
        ("grep -n TWO -i docs/a.txt", "2:two\n"),
        ("grep -v o docs/a.txt; grep -c o docs/a.txt; grep nope docs/a.txt; echo $?", "three\n2\n1\n"),
        ("grep -r two docs", "docs/a.txt:two\ndocs/deep/c.rs:    two();\n"),
        ("grep -rl two", "./docs/a.txt\n./docs/deep/c.rs\n"),
        ("grep two docs/*", "docs/a.txt:two\ngrep: docs/deep: that is a folder\n"),
        ("seq 9 | grep -C1 5; seq 9 | grep -A1 -n '[26]'", "4\n5\n6\n2:2\n3-3\n--\n6:6\n7-7\n"),
        ("grep -oE '[a-z]+' docs/b.txt | head -2", "pears\napples\n"),
        ("grep -w tw docs/a.txt || echo none", "none\n"),
        ("grep '(' docs/deep/c.rs | wc -l; grep -E '(' docs/a.txt", "2\ngrep: a ')' is missing\n"),
        ("find docs -name '*.txt' -size -1k; find -iname C.RS; find docs -maxdepth 1 -type d", "./docs/deep/c.rs\ndocs\ndocs/deep\n"),
        ("find docs -name '*.txt' -exec wc -l {} \\;", "3 docs/a.txt\n3 docs/b.txt\n"),
        ("find docs -name '*.txt' -delete; ls docs; find . -empty", "deep/\n./models\n"),
    ]);
}

#[test]
fn working_with_text() {
    check(&[
        ("head -2 docs/a.txt; tail -n 1 docs/a.txt; tail -n +3 docs/a.txt", "one\ntwo\nthree\nthree\n"),
        ("head -c 2 docs/a.txt; echo; echo -n ab | tail -c 1; echo", "on\nb\n"),
        ("seq 100 | head -3 | tail -1; seq 3 | tail; seq 2 | head -0", "3\n1\n2\n3\n"),
        ("wc docs/a.txt docs/b.txt", "      3       3      14 docs/a.txt\n      3       6      24 docs/b.txt\n      6       9      38 total\n"),
        ("sort docs/a.txt; sort -r docs/a.txt | head -1", "one\nthree\ntwo\ntwo\n"),
        ("sort -n docs/b.txt; sort -k2 docs/b.txt | cut -d' ' -f2", "1 fig\n2 pears\n10 apples\napples\nfig\npears\n"),
        ("printf 'b\\na\\nb\\n' | sort | uniq -c; printf 'b\\na\\nb\\n' | sort -u", "      1 a\n      2 b\na\nb\n"),
        ("echo a,b,c | cut -d, -f1,3; echo abcdef | cut -c2-4", "a,c\nbcd\n"),
        ("echo Hello | tr a-z A-Z; echo aabbc | tr -s b; echo a1b2 | tr -d '[:digit:]'; echo a-b | tr -c 'a-z\\n' _", "HELLO\naabc\nab\na_b\n"),
        ("sed s/o/0/ docs/a.txt", "0ne\ntw0\nthree\n"),
        ("echo aaa | sed 's/a/b/g; s/b/c/2'", "bcb\n"),
        ("sed -n 2p docs/a.txt; sed 2d docs/a.txt; sed -n '/one/,/two/p' docs/a.txt; sed '$!d' docs/a.txt", "two\none\nthree\none\ntwo\nthree\n"),
        ("echo 'john smith' | sed -E 's/(\\w+) (\\w+)/\\2, \\1/'; echo a/b | sed 's|/|-|'; echo x | sed 's/x/[&]/'", "smith, john\na-b\n[x]\n"),
        ("sed -i s/one/1/ docs/a.txt; head -1 docs/a.txt; echo ab | sed 's/x*/-/g'", "1\n-a-b-\n"),
        ("echo abc | rev; tac docs/a.txt; echo x | nl; seq 3 | paste -s -d+ | bc", "cba\nthree\ntwo\none\n     1  x\n6\n"),
        ("paste -d: docs/a.txt docs/b.txt | head -1; echo 'a bb\nccc d' | column -t", "one:2 pears\na    bb\nccc  d\n"),
        ("echo abcdefg | fold -w 3; seq 1 2 5; seq 3 -1 1 | xargs; seq 0.5 0.5 1.5; seq -s, 3", "abc\ndef\ng\n1\n3\n5\n3 2 1\n0.5\n1.0\n1.5\n1,2,3\n"),
        ("seq 4 | xargs -n 2 echo x; echo a b | xargs -I{} echo [{}]; yes | head -2", "x 1 2\nx 3 4\n[a b]\ny\ny\n"),
        ("cmp docs/a.txt docs/b.txt; diff docs/a.txt docs/a.txt && echo same", "docs/a.txt docs/b.txt differ: byte 1, line 1\nsame\n"),
        ("sed 's/two/2/; 3a four' docs/a.txt > n; diff docs/a.txt n", "2c2\n< two\n---\n> 2\n3a4\n> four\n"),
        ("echo 'hello world' | base64; echo aGVsbG8gd29ybGQK | base64 -d; echo -n a | base64", "aGVsbG8gd29ybGQK\nhello world\nYQ==\n"),
        ("echo -n abc | sha256sum", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  -\n"),
        ("seq 100 | sha256sum", "93d4e5c77838e0aa5cb6647c385c810a7c2782bf769029e6c420052048ab22bb  -\n"),
        ("echo -n 'Hello, RustOS 1!x' | hexdump", "00000000: 4865 6c6c 6f2c 2052 7573 744f 5320 3121  Hello, RustOS 1!\n00000010: 78                                       x\n"),
        ("printf '%05.1f|%-4s|%4d|%x|%c%%\\n' 3.14159 ab 42 255 xyz; printf '%s\\n' a b", "003.1|ab  |  42|ff|x%\na\nb\n"),
        ("echo -e 'a\\tb\\x41\\033'; echo -n no; echo", "a\tbA\u{1b}\nno\n"),
        ("seq 5 | shuf | sort -n | tr '\\n' ' '; echo", "1 2 3 4 5 \n"),
    ]);
}

#[test]
fn the_language() {
    check(&[
        ("echo 'a  b' \"c  d\" e  f \\$x", "a  b c  d e f $x\n"),
        ("x=5; echo $x ${x}0 \"$x\" '$x' ${#x} $((x*2+1)) $(($x%3))", "5 50 5 $x 1 11 2\n"),
        ("x='a  b'; echo $x; echo \"$x\"; echo ${none:-z} ${x:+set} [$none]", "a b\na  b\nz set []\n"),
        ("f=/a/b.tar.gz; echo ${f%.gz} ${f%%.*} ${f##*/} ${f#/a}", "/a/b.tar /a/b b.tar.gz /b.tar.gz\n"),
        ("echo $(echo in $(echo deep)) `echo old`; echo \"$(printf 'a\\n\\n')\"", "in deep old\na\n"),
        ("true && echo yes || echo no; false && echo yes || echo no; ! false; echo $?", "yes\nno\n0\n"),
        ("echo a{1..3} {x,y}z {c..a} {1} a{b,{c,d}}", "a1 a2 a3 xz yz c b a {1} ab ac ad\n"),
        ("for i in 1 2 3 4; do if [ $i -eq 2 ]; then continue; fi; if [ $i = 4 ]; then break; fi; echo $i; done", "1\n3\n"),
        ("i=0; while [ $i -lt 3 ]; do i=$((i+1)); done; echo $i; until [ $i -le 1 ]; do i=$((i-1)); done; echo $i", "3\n1\n"),
        ("for a in 1 2; do for b in 1 2; do [ $b = 2 ] && continue 2; echo $a$b; done; done", "11\n21\n"),
        ("if false; then echo a; elif true; then echo b; else echo c; fi", "b\n"),
        ("greet() { echo hi $1 $#; return 3; }; greet you and me; echo $?", "hi you 3\n3\n"),
        ("fact() { if [ $1 -le 1 ]; then echo 1; else echo $(($1 * $(fact $(($1-1))))); fi; }; fact 6", "720\n"),
        ("cat docs/a.txt | while read line; do echo \"<$line>\"; done", "<one>\n<two>\n<three>\n"),
        ("while read n what; do echo $what=$n; done < docs/b.txt | sort | head -1", "apples=10\n"),
        ("(cd docs; x=1; pwd); pwd; echo [$x]", "/docs\n/\n[]\n"),
        ("{ echo a; echo b; } > f; cat < f; cat <<< text", "a\nb\ntext\n"),
        ("ls nope 2> e; cat e; ls nope 2>/dev/null; ls nope 2>&1 | wc -l", "ls: nope: no such file or folder\n1\n"),
        ("echo $?; nope; echo $?", "0\nnope: command not found, see: help\n127\n"),
        ("gerp x; curl x", "gerp: command not found, did you mean 'grep'?\ncurl: needs a network, and IronMind has no network driver yet\n"),
        ("x=1 echo [$x]; x=2 sh -c 'echo $x'; echo [$x]", "[]\n2\n[]\n"),
        ("alias hi='echo hello | tr h H'; hi; alias ls='ls -1'; ls docs; unalias hi; hi", "Hello\na.txt\nb.txt\ndeep/\nhi: command not found, see: help\n"),
        ("echo one # comment\n\n# only a comment\necho a#b", "one\na#b\n"),
        ("echo 'two\nlines'", "two\nlines\n"),
        ("for i in 1 2\ndo\necho $i |\ncat\ndone", "1\n2\n"),
        ("echo a; !!", "!!: there is no earlier command\n"),
        ("echo one\n!!", "one\necho one\none\n"),
        ("echo a &", "syntax: '&' is not supported: use 'run' for jobs in the background\n"),
        ("echo )", "syntax: unexpected ')'\n"),
        ("done", "syntax: unexpected 'done'\n"),
        ("echo a | | b", "syntax: unexpected '|'\n"),
        ("echo $((1/0)); echo $((2**10 - (3<<2) + (5>4 && !0)))", "shell: cannot divide by zero\n1013\n"),
        ("test -d docs && [ -f docs/a.txt -a ! -e nope ] && echo ok; [ a", "ok\n[: a ']' is missing\n"),
        ("cat", "cat: name a file, or send text with a pipe: echo hi | ...\n"),
        ("ls -y", "ls: '-y' is not an option here, see: help ls\n"),
    ]);
}

#[test]
fn scripts_take_arguments() {
    let mut c = Computer::new();
    c.os.files.insert("/s.sh".into(), Some(b"#!/bin/sh\nx=inside\nfor a in \"$@\"; do echo \"$a\"; done\ncd docs\nexit 4\necho never\n".to_vec()));
    assert_eq!(c.run("sh s.sh a 'b c'; echo $? [$x]; pwd"), "a\nb c\n4 []\n/\n");
    assert_eq!(c.run("./s.sh; echo $?"), "4\n");
    assert_eq!(c.run("source s.sh; echo $x; pwd"), "inside\n/docs/docs\n".replace("/docs/docs", "/docs"));
    assert!(!c.shell.line("exit", &mut c.os));
    assert!(c.shell.line("echo", &mut c.os));
}

#[test]
fn about_the_system() {
    check(&[
        ("date; date +%F; date -d @0 '+%A %j %I%p'", "Wed 16 Dec 2026 20:05:09\n2026-12-16\nThursday 001 12AM\n"),
        ("cal 2 2026", "   February 2026    \nSu Mo Tu We Th Fr Sa\n 1  2  3  4  5  6  7\n 8  9 10 11 12 13 14\n15 16 17 18 19 20 21\n22 23 24 25 26 27 28\n"),
        ("uname -a; uname; nproc; whoami", "IronMind ironmind 0.6 x86_64\nIronMind\n8\nroot\n"),
        ("time true; expr 2 + 3 '*' 4; expr 7 = 8", "1.500 ms\n14\n0\n"),
        ("run train; kill 3; dmesg", "done\nkill: no such job\ndmesg: this does not work here\n"),
        ("which ls foo", "ls is built in: list files\nwhich: foo: command not found, see: help\n"),
        ("man pwd; pwd --help", "pwd - show the current folder\nusage: pwd \npwd - show the current folder\nusage: pwd \n"),
        ("echo a; history", "a\n    1  echo a; history\n"),
        ("free | head -2", "             total    used    free\nKernel:        32M       0     32M\n"),
    ]);
    let mut c = Computer::new();
    c.run("sleep 1.5; sleep 2m");
    assert_eq!(c.os.slept, 121_500);
    c.run("  ask What's up; is \"it\" | fine?");
    assert_eq!(c.os.asked, ["ask What's up; is \"it\" | fine?"]);
}

#[test]
fn ctrl_c_ends_everything() {
    for command in ["while true; do echo x; done", "yes", "yes | cat; echo never", "f() { f2; }; f2() { while :; do :; done; }; f; echo never", "top"] {
        let mut c = Computer::new();
        c.shell.color = true;
        c.os.patience = Some(500);
        let out = c.run(command);
        assert!(out.ends_with("^C\n") && !out.contains("never"), "{command}: {out}");
        c.os.patience = None;
        assert_eq!(c.run("echo $?"), "130\n");
    }
}

#[test]
fn every_command_survives_odd_arguments() {
    for command in COMMANDS {
        for args in ["", " -", " --", " -n", " x", " -5 docs", " docs/a.txt", " docs/a.txt docs/b.txt", " '' ''", " / /", " -1 -2 -3", " \u{e9} \u{4f60}", " 0", " 99999999999999999999"] {
            for input in ["", " < docs/b.txt", " < /dev/null"] {
                let mut c = Computer::new();
                c.os.patience = Some(3000);
                let line = format!("{}{args}{input}", command.name);
                let out = c.run(&line);
                assert!(!out.contains(&format!("{}: command not found", command.name)), "{line}: {out}");
            }
        }
    }
}

/// The task that runs the shell has a stack of 1 MB.
#[test]
fn deep_nesting_is_refused_in_time() {
    let work = || {
        let mut c = Computer::new();
        assert!(c.run("f() { echo $(f); }; f").contains("nested too deeply"));
        assert!(c.run("f() { { { (f | cat) > x; }; }; }; f").contains("nested too deeply"));
        assert!(c.run(&("{ ".repeat(500) + "echo" + &" ;}".repeat(500))).contains("nested too deeply"));
        assert!(c.run(&format!("echo $(({}1", "(".repeat(5000))).is_empty());
        c.shell.cancel();
        assert!(c.run(&format!("echo $(({}1{}))", "(".repeat(5000), ")".repeat(5000))).contains("nested too deeply"));
        assert!(c.run(&format!("echo x | grep -E '{}'", "(".repeat(5000))).contains("nested too deeply"));
        assert!(c.run(&format!("echo {}", "$(echo ".repeat(150) + &")".repeat(150))).contains("nested too deeply"));
    };
    std::thread::Builder::new().stack_size(700 << 10).spawn(work).unwrap().join().unwrap();
}

#[test]
fn sizes_are_limited() {
    let mut c = Computer::new();
    assert!(c.run("x=aaaaaaaaaaaaaaaa; while true; do x=$x$x; done 2>&1 | head -1 | cat").contains("too long"));
    assert!(c.run("seq 99999999 | wc -l").contains("too much output"));
    assert!(c.run("seq 99999999 > f; ls f").contains("f: no such file"));
    assert_eq!(c.run("while true; do echo x; done | head -2"), "x\nx\n");
    assert!(c.run("yes | head -9999999").contains("too much input"));
    assert!(c.run("echo {1..999999}").contains("too many words"));
    c.os.files.insert("/big".into(), Some(vec![b'x'; 9 << 20]));
    assert_eq!(c.run("cat big"), "cat: big: the file is too large for this\n");
    assert_eq!(c.run("cp big copy; ls -h -l copy"), "file  9.0M  copy\n");
}

#[test]
fn completion() {
    let mut c = Computer::new();
    c.os.files.insert("/docs/other file.txt".into(), Some(vec![]));
    let mut go = |line: &str, folder: &str| {
        let r = complete(line, folder, &mut |p| c.os.list(p).unwrap_or_default());
        (r.line, r.options.join(" "))
    };
    let one = |line: &str| (line.to_string(), String::new());
    assert_eq!(go("neo", "/"), one("neofetch "));
    assert_eq!(go("un", "/"), ("un".into(), "uniq uname unalias unset".into()));
    assert_eq!(go("cat do", "/"), one("cat docs/"));
    assert_eq!(go("cat docs/", "/"), ("cat docs/".into(), "a.txt b.txt deep/ other file.txt".into()));
    assert_eq!(go("cat docs/a", "/"), one("cat docs/a.txt "));
    assert_eq!(go("cat ../docs/o", "/models"), one("cat ../docs/other\\ file.txt "));
    assert_eq!(go("cd d", "/docs"), one("cd deep/"));
    assert_eq!(go("cd a", "/docs"), one("cd a"));
    assert_eq!(go("ls | sor", "/"), one("ls | sort "));
    assert_eq!(go("man gre", "/"), one("man grep "));
    assert_eq!(go("echo >mod", "/docs"), one("echo >mod"));
    assert_eq!(go("cat ~/mo", "/docs"), one("cat ~/models/"));
}

#[test]
fn colors_only_go_to_the_screen() {
    let mut c = Computer::new();
    c.shell.color = true;
    assert_eq!(c.run("ls docs/deep"), "\u{1b}[32mx\u{1b}[0m".replace("\u{1b}[32mx\u{1b}[0m", "c.rs\n"));
    assert!(c.run("ls docs").contains("\u{1b}[1;34mdeep/\u{1b}[0m"));
    assert_eq!(c.run("grep two docs/a.txt"), "\u{1b}[1;31mtwo\u{1b}[0m\n");
    assert_eq!(c.run("ls docs > f; cat f; ls docs | cat"), "a.txt\nb.txt\ndeep\n".repeat(2));
    assert_eq!(c.run("nope"), "\u{1b}[31mnope: command not found, see: help\n\u{1b}[0m");
    assert!(c.run("neofetch").contains("IronMind"));
    assert!(c.run("help").len() > 2000);
}

#[test]
fn sha256_in_parts_matches_one_piece() {
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7919 % 251) as u8).collect();
    let mut whole = crate::Sha256::new();
    whole.add(&data);
    let whole = whole.finish();
    for cuts in [[0, 1, 2], [63, 64, 65], [5, 130, 999], [1000, 1000, 1000]] {
        let mut parts = crate::Sha256::new();
        let mut at = 0;
        for cut in cuts.into_iter().chain([1000]) {
            parts.add(&data[at..cut]);
            at = cut;
        }
        assert_eq!(parts.finish(), whole, "{cuts:?}");
    }
}


#[test]
fn walking_in_one_go_changes_nothing() {
    // Names that sort differently by whole path ("a-b" before "a/c") and by part.
    let commands = "mkdir -p /a/c /a-b /a.d/e; touch /a/c/x /a-b/y /a/z; find /; tree /; du -a /docs; find / -name '*.txt'; ls -R /a; find /a -maxdepth 1; cp /docs/a.txt /a/copy.txt; cat /a/copy.txt; cp -r /docs /d2; ls -R /d2; du /docs/a.txt";
    let mut slow = Computer::new();
    let mut fast = Computer::new();
    fast.os.fast = true;
    let (a, b) = (slow.run(commands), fast.run(commands));
    assert!(a.contains("a-b") && a.contains("deep/c.rs"), "{a}");
    assert_eq!(a, b);
}

#[test]
fn modes_mean_what_linux_users_expect() {
    use files::parse_mode;
    assert_eq!(parse_mode("644", 0), Ok(READ));
    assert_eq!(parse_mode("600", READ), Ok(0));
    assert_eq!(parse_mode("666", 0), Ok(READ | WRITE));
    assert_eq!(parse_mode("755", 0), Ok(READ));
    assert_eq!(parse_mode("o+w", READ), Ok(READ | WRITE));
    assert_eq!(parse_mode("a-r", READ | WRITE), Ok(WRITE));
    assert_eq!(parse_mode("go=r", WRITE), Ok(READ));
    assert_eq!(parse_mode("+r", 0), Ok(READ));
    assert!(parse_mode("u-w", READ).unwrap_err().contains("owners always"));
    assert!(parse_mode("9z", 0).is_err() && parse_mode("o+q", 0).is_err() && parse_mode("888", 0).is_err());
    let mut c = Computer::new();
    assert_eq!(c.run("chmod 600 /docs/a.txt"), "chmod: /docs/a.txt: files have no owners here\n");
    assert_eq!(c.run("whoami; id"), "root\nuid=0(root) gid=0(root) groups=0(root)\n");
    c.shell.set_user("bob", 1000, "/home/bob");
    assert_eq!(c.run("whoami; id; echo $HOME"), "bob\nuid=1000(bob) gid=1000(bob) groups=1000(bob)\n/home/bob\n");
}

#[test]
fn held_changes_wait_for_a_yes() {
    let mut c = Computer::new();
    c.os.holds = true;
    let before = c.os.files.clone();
    assert_eq!(c.run("cd docs; try mv /docs/a.txt /moved; pwd; cat a.txt"), "2 changes held as 1: review 1, then accept 1 or discard 1\n/docs\none\ntwo\nthree\n");
    assert_eq!(c.os.files, before);
    assert_eq!(c.run("cd /; try 'sed -i s/two/2/ docs/a.txt; echo new > n'"), "2 changes held as 2: review 2, then accept 2 or discard 2\n");
    assert_eq!(c.run("review"), "   1  2 changes    root     mv /docs/a.txt /moved\n   2  2 changes    root     sed -i s/two/2/ docs/a.txt; echo new > n\n");
    assert_eq!(c.run("review 2 docs"), "~ /docs/a.txt  14 -> 12\n+ /n  - -> 4\n\n/docs/a.txt\n2c2\n< two\n---\n> 2\n");
    assert_eq!(c.run("accept 2 n"), "accept: it takes all of them; first discard what you do not want\n");
    assert_eq!(c.run("discard 2 n; accept 2; cat docs/a.txt; ls n"), "discarded n\naccepted 1 change\none\n2\nthree\nls: n: no such file or folder\n");
    assert_eq!(c.run("discard; review; accept"), "discarded 1\naccept: no changes are held\n");
    assert_eq!(c.run("try ls docs"), "a.txt  b.txt  deep/\nno files changed\n");
    assert_eq!(c.run("try; accept 9"), "try: give it a command, for example: try mv docs old\naccept: there are no such held changes\n");
    assert_eq!(c.run("try try ls"), "try: changes are held already\nno files changed\n");
}

#[test]
fn large_copies_happen_whole_or_not_at_all() {
    let mut c = Computer::new();
    c.os.holds = true;
    assert_eq!(c.run("cp -r docs copy; ls copy; ls"), "a.txt  b.txt  deep/\ncopy/  docs/  models/  my file\n");
    assert!(c.os.held.is_empty());
    // Stopped halfway, nothing of it stays.
    let before = c.os.files.clone();
    c.os.patience = Some(c.os.checks + 5);
    let said = c.run("cp -r copy again");
    assert!(said.contains("cp: nothing was changed"), "{said}");
    assert_eq!(c.os.files, before);
    assert!(c.os.held.is_empty());
}

/// Repositories go back and forth between the real Git and this one.
#[test]
fn git_understands_the_repositories_and_makes_them() {
    let dir = std::env::temp_dir().join(format!("iron-git-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("r")).unwrap();
    let git = |line: &str| {
        let out = std::process::Command::new("sh").args(["-ec", line]).current_dir(dir.join("r")).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(out.status.success(), "{line}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    fn load(c: &mut Computer, from: &std::path::Path, to: &str) {
        for e in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
            let path = format!("{to}/{}", e.file_name().to_str().unwrap());
            let folder = e.path().is_dir();
            c.os.files.insert(path.clone(), (!folder).then(|| std::fs::read(e.path()).unwrap()));
            if folder {
                load(c, &e.path(), &path);
            }
        }
    }
    let save = |c: &Computer| {
        std::fs::remove_dir_all(dir.join("r")).unwrap();
        std::fs::create_dir_all(dir.join("r")).unwrap();
        for (p, f) in c.os.files.iter().filter_map(|(p, f)| Some((p.strip_prefix("/r/")?, f))) {
            match f {
                None => std::fs::create_dir_all(dir.join("r").join(p)).unwrap(),
                Some(d) => std::fs::write(dir.join("r").join(p), d).unwrap(),
            }
        }
    };
    // Made here, read there.
    let mut c = Computer::new();
    c.os.holds = true;
    assert_eq!(c.run("git status"), "git: not inside a repository, make one with: git init\n");
    assert_eq!(c.run("mkdir /r; cd /r; git init"), "an empty repository in /r/.git\n");
    assert_eq!(c.run("git config user.name 'A Developer'; git config user.email a@example.org; git config user.name"), "A Developer\n");
    c.run("mkdir -p src/deep; seq 30 > src/deep/n; echo hi > src.txt; mkdir target; echo no > target/big; echo target/ > .gitignore; echo x > x.log");
    assert_eq!(c.run("git status"), "on main, no commits yet\n?? .gitignore\n?? src.txt\n?? src/deep/n\n?? x.log\n");
    assert_eq!(c.run("git add .gitignore src src.txt; git status"), "on main, no commits yet\nA  .gitignore\nA  src.txt\nA  src/deep/n\n?? x.log\n");
    assert!(c.run("git commit -m First").starts_with("[main "));
    assert_eq!(c.run("git commit -m Again"), "git commit: nothing was changed\ngit: nothing to commit; choose files with: git add\n");
    c.run("sed -i 's/^15$/fifteen/' src/deep/n; rm src.txt");
    let here = c.run("git diff");
    assert_eq!(c.run("git status"), "on main\n D src.txt\n M src/deep/n\n?? x.log\n");
    save(&c);
    assert_eq!(git("git fsck --strict 2>&1"), "");
    let there: String = git("git -c core.fileMode=false diff").lines().filter(|l| !l.starts_with("diff ") && !l.starts_with("index ") && !l.starts_with("deleted ")).map(|l| l.split(" @@").next().map_or(String::new(), |s| if l.starts_with("@@") { s.to_string() + " @@\n" } else { l.to_string() + "\n" })).collect();
    // Git leaves out ",1" and shows the function around a change.
    assert_eq!(here.replace("-1,1 +0,0", "-1 +0,0"), there);
    // Branches.
    let out = c.run("git switch -c next; git commit -am 'Fifteen'; git log --oneline | wc -l; git branch");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!((lines[0], &lines[2..]), ("on next", &["2", "  main", "* next"][..]), "{out}");
    assert_eq!(c.run("git switch main; cat src.txt; sed -n 15p src/deep/n"), "on main\nhi\n15\n");
    c.run("echo mine >> src.txt");
    assert!(c.run("git switch next").contains("would be lost"));
    assert_eq!(c.run("git restore src.txt; git status; git switch next; ls src.txt"), "on main\n?? x.log\non next\nls: src.txt: no such file or folder\n");
    assert!(c.run("git switch main; git merge next; git log -n 1").contains("Fifteen"));
    save(&c);
    assert_eq!(git("git fsck --strict 2>&1; git status --porcelain"), "?? x.log\n");
    // Made there and packed, read here.
    git("git config user.name B; git config user.email b@x; for i in 1 2 3 4 5; do echo $i >> src/deep/n; git commit -qam \"No $i\"; done; git tag -a v1 -m tagged; git gc -q");
    let mut c = Computer::new();
    c.os.files.insert("/r".into(), None);
    load(&mut c, &dir.join("r"), "/r");
    assert_eq!(c.run("cd /r/src; git log --oneline | head -n 2 | cut -c10-; git status"), "No 5\nNo 4\non main\n?? x.log\n");
    assert_eq!(c.run("git rev-parse v1~2"), git("git rev-parse v1~2"));
    assert!(c.run("git show HEAD").ends_with(" 4\n+5\n"));
    assert_eq!(c.run("git branch"), "* main\n  next\n");
    // A failed or stopped command changes nothing.
    c.os.holds = true;
    let before = c.os.files.clone();
    c.run("echo new > /r/new; git add /r/new missing");
    c.os.files.remove("/r/new");
    assert_eq!(c.os.files, before);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn passwords_are_stretched_as_in_openssl() {
    let hex = |k: Option<[u8; 32]>| k.unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(hex(crate::scrypt(b"correct horse", b"a salt", 4)), "2ebbd42944e900b9d39b89c462fa38682ac0a7de76225cf02c4145838c1d0d2e");
    // A password longer than a block of SHA-256.
    assert_eq!(hex(crate::scrypt(&[b'p'; 70], b"NaCl", 10)), "fd23256fb4ea5dd634b059ef3eab4ee52f04b2546281f32bd60c08c9afc42c29");
    assert_eq!(crate::scrypt(b"p", b"s", 0), None);
    assert_eq!(crate::scrypt(b"p", b"s", 21), None);
}
