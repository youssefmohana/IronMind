//! Finds in the output of compilers and tests what went wrong, and where.

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub file: String,
    /// From 1.
    pub line: usize,
    pub text: String,
}

/// "src/lib.rs:41:5", also with a ":" or ")" after it.
fn place(word: &str) -> Option<(&str, usize)> {
    let word = word.trim_end_matches([':', ')', ',']);
    let mut parts = word.splitn(3, ':');
    let (file, line) = (parts.next()?, parts.next()?.parse().ok()?);
    let column = parts.next().is_none_or(|c| c.bytes().all(|b| b.is_ascii_digit()));
    (column && !file.is_empty() && line > 0).then_some((file, line))
}

/// Errors and failed tests, without warnings, each once.
pub fn problems(output: &str) -> Vec<Problem> {
    let mut out: Vec<Problem> = Vec::new();
    let mut add = |(file, line): (&str, usize), text: &str| {
        let p = Problem { file: file.trim_start_matches("./").into(), line, text: text.trim().into() };
        if !out.contains(&p) && out.len() < 1000 {
            out.push(p);
        }
    };
    // Rust says what first, and the place after it.
    let mut said: Option<&str> = None;
    let mut lines = output.lines().peekable();
    while let Some(l) = lines.next() {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix("--> ") {
            if let (Some(text), Some(at)) = (said.take(), place(rest)) {
                add(at, text);
            }
        } else if let Some((_, at)) = t.split_once("panicked at ") {
            if let Some(at) = place(at) {
                add(at, lines.peek().unwrap_or(&""));
            }
        } else if let Some((at, text)) = l.split_once(": error: ").or_else(|| l.split_once(": fatal error: ")) {
            if let Some(at) = place(at) {
                add(at, text);
            }
        } else if l.starts_with("error") {
            said = l.split_once(": ").map(|(_, t)| t);
        } else if l.starts_with("warning") {
            said = None;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_found_in_what_rust_and_c_say() {
        let text = "warning: unused\n --> src/a.rs:1:1\nerror[E0308]: mismatched types\n  --> src/lib.rs:41:5\n   |\n\
                    error: could not compile `x`\n./m.c:3:14: error: expected ';'\nm.c:9:1: warning: no\n\
                    thread 'tests::adds' (12) panicked at src/lib.rs:7:9:\nassertion failed: a == b\nnote: run\n";
        let found: Vec<_> = problems(text).into_iter().map(|p| (p.file, p.line, p.text)).collect();
        let want = [("src/lib.rs", 41, "mismatched types"), ("m.c", 3, "expected ';'"), ("src/lib.rs", 7, "assertion failed: a == b")];
        assert_eq!(found, want.map(|(f, l, t)| (f.into(), l, t.into())));
        assert!(problems("all is well: 3:4\nerror: \n --> :0:0\n").is_empty());
    }
}
