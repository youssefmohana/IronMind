//! Colours for code: comments, strings, numbers, keywords and types. A small scanner
//! that looks at one line at a time, given how the line before ended.

use crate::theme::theme;
use crate::canvas::Color;
use alloc::vec::Vec;

/// Longer lines stay in one colour after this many characters.
const MOST: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Keyword,
    String,
    Number,
    Type,
    Comment,
}

impl Kind {
    pub fn color(self) -> Color {
        match self {
            Kind::Keyword => theme().keyword,
            Kind::String => theme().string,
            Kind::Number => theme().number,
            Kind::Type => theme().kind,
            Kind::Comment => theme().comment,
        }
    }
}

/// How a line ended.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Code,
    /// In comments this deep.
    Comment(u8),
    /// In a string that ends with this character, three times or once.
    Text(char, bool),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Language {
    None,
    Rust,
    C,
    Python,
    Script,
    Toml,
    Shell,
    Markdown,
}

const RUST: &str = " as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self static struct super trait true type unsafe use where while ";
const C: &str = " auto break case char class const continue default delete do double else enum extern false float for goto if inline int long namespace new nullptr private public register return short signed sizeof static struct switch template this true typedef typename union unsigned using virtual void volatile while bool ";
const PYTHON: &str = " False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return self try while with yield ";
const SCRIPT: &str = " async await break case catch class const continue default delete do else export extends false finally for from function if import in instanceof interface let new null of return static super switch this throw true try type typeof undefined var void while yield ";
const SHELL: &str = " case cd do done echo elif else esac exit export fi for function if in local return set then try until while ";

impl Language {
    /// By the end of the file's name.
    pub fn of(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or(path);
        match name.rsplit_once('.').map_or(name, |(_, end)| end) {
            "rs" => Language::Rust,
            "c" | "h" | "cc" | "cpp" | "hpp" => Language::C,
            "py" => Language::Python,
            "js" | "ts" | "jsx" | "tsx" | "json" | "mjs" => Language::Script,
            "toml" | "ini" | "cfg" | "conf" => Language::Toml,
            "sh" | "bash" | "Makefile" | "Dockerfile" => Language::Shell,
            "md" => Language::Markdown,
            _ => Language::None,
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            Language::Rust => RUST,
            Language::C => C,
            Language::Python => PYTHON,
            Language::Script => SCRIPT,
            Language::Shell => SHELL,
            Language::Toml => " true false ",
            Language::None | Language::Markdown => "",
        }
    }

    /// What starts a comment up to the end of the line.
    pub fn comment(self) -> &'static str {
        match self {
            Language::Rust | Language::C | Language::Script => "//",
            Language::Python | Language::Toml | Language::Shell => "#",
            Language::None | Language::Markdown => "",
        }
    }
}

fn starts(line: &[char], at: usize, with: &str) -> bool {
    !with.is_empty() && with.chars().enumerate().all(|(k, c)| line.get(at + k) == Some(&c))
}

/// Call `paint(from, to, kind)` for each part of a line that is not plain. Returns how
/// the line ends.
pub fn scan(lang: Language, line: &[char], state: State, mut paint: impl FnMut(usize, usize, Kind)) -> State {
    if lang == Language::None {
        return State::Code;
    }
    let line = &line[..line.len().min(MOST)];
    if lang == Language::Markdown {
        return markdown(line, state, paint);
    }
    let blocks = matches!(lang, Language::Rust | Language::C | Language::Script);
    let mut state = state;
    let mut i = 0;
    while i < line.len() {
        let from = i;
        match state {
            State::Comment(deep) => {
                let mut deep = deep;
                while i < line.len() && deep > 0 {
                    if starts(line, i, "*/") {
                        deep -= 1;
                        i += 2;
                    } else if lang == Language::Rust && starts(line, i, "/*") {
                        deep = deep.saturating_add(1);
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                state = if deep == 0 { State::Code } else { State::Comment(deep) };
                paint(from, i.min(line.len()), Kind::Comment);
            }
            State::Text(quote, triple) => {
                let mut ended = false;
                while i < line.len() && !ended {
                    if line[i] == '\\' {
                        i += 2;
                    } else if triple && line[i..].len() >= 3 && line[i..i + 3].iter().all(|c| *c == quote) {
                        (i, ended) = (i + 3, true);
                    } else {
                        ended = !triple && line[i] == quote;
                        i += 1;
                    }
                }
                if ended {
                    state = State::Code;
                }
                paint(from, i.min(line.len()), Kind::String);
            }
            State::Code => {
                let c = line[i];
                if starts(line, i, lang.comment()) && (lang != Language::Shell || i == 0 || line[i - 1] == ' ') {
                    paint(i, line.len(), Kind::Comment);
                    return State::Code;
                }
                if blocks && starts(line, i, "/*") {
                    paint(i, i + 2, Kind::Comment);
                    state = State::Comment(1);
                    i += 2;
                } else if c == '"' || c == '\'' && lang != Language::Rust || c == '`' && lang == Language::Script {
                    let triple = matches!(lang, Language::Python | Language::Toml) && line.len() >= i + 3 && line[i..i + 3].iter().all(|k| *k == c);
                    i += if triple { 3 } else { 1 };
                    paint(from, i, Kind::String);
                    state = State::Text(c, triple);
                } else if c == '\'' {
                    // In Rust a letter in quotes, or the name of a lifetime.
                    let end = if line.get(i + 1) == Some(&'\\') { line[i + 2..].iter().skip(1).position(|k| *k == '\'').map(|k| i + 3 + k) } else { (line.get(i + 2) == Some(&'\'')).then_some(i + 2) };
                    i = end.map_or(i + 1, |e| e + 1);
                    if end.is_some() {
                        paint(from, i, Kind::String);
                    }
                } else if c.is_ascii_digit() {
                    while i < line.len() && (line[i].is_ascii_alphanumeric() || line[i] == '_' || line[i] == '.' && line.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
                        i += 1;
                    }
                    paint(from, i, Kind::Number);
                } else if c.is_alphabetic() || c == '_' {
                    while i < line.len() && (line[i].is_alphanumeric() || line[i] == '_') {
                        i += 1;
                    }
                    let word = &line[from..i];
                    if is_keyword(lang.keywords(), word) {
                        paint(from, i, Kind::Keyword);
                    } else if c.is_uppercase() && word.iter().any(|c| c.is_lowercase()) {
                        paint(from, i, Kind::Type);
                    }
                } else {
                    i += 1;
                }
            }
        }
    }
    match state {
        // These end with the line, or go on only after a backslash.
        State::Text(quote, false) if quote != '`' && lang != Language::Rust && lang != Language::Shell && line.last() != Some(&'\\') => State::Code,
        s => s,
    }
}

fn is_keyword(list: &str, word: &[char]) -> bool {
    list.split(' ').any(|k| !k.is_empty() && k.chars().eq(word.iter().copied()))
}

fn markdown(line: &[char], state: State, mut paint: impl FnMut(usize, usize, Kind)) -> State {
    let fence = starts(line, 0, "```");
    let inside = state != State::Code;
    if fence || inside {
        paint(0, line.len(), Kind::String);
        return if fence != inside { State::Text('`', true) } else { State::Code };
    }
    match line.first() {
        Some('#') => paint(0, line.len(), Kind::Keyword),
        Some('>') => paint(0, line.len(), Kind::Comment),
        _ => {
            // `code` within a line.
            let ticks: Vec<usize> = line.iter().enumerate().filter(|(_, c)| **c == '`').map(|(i, _)| i).collect();
            ticks.chunks_exact(2).for_each(|p| paint(p[0], p[1] + 1, Kind::String));
        }
    }
    State::Code
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    /// One letter for the kind of each character.
    fn show(lang: Language, text: &str) -> String {
        let mut state = State::Code;
        let mut out = Vec::new();
        for l in text.split('\n') {
            let l: Vec<char> = l.chars().collect();
            let mut s = vec!['.'; l.len()];
            state = scan(lang, &l, state, |a, b, k| {
                s[a..b].fill(match k {
                    Kind::Keyword => 'k',
                    Kind::String => 's',
                    Kind::Number => 'n',
                    Kind::Type => 't',
                    Kind::Comment => 'c',
                })
            });
            out.push(s.into_iter().collect::<String>());
        }
        out.join("\n")
    }

    #[test]
    fn code_gets_its_colours() {
        assert_eq!(show(Language::Rust, "let x: Vec<u8> = 0x1F; // no"), "kkk....ttt.......nnnn..ccccc");
        assert_eq!(show(Language::Rust, "a /* b /* c\n*/ d */ e \"q\\\"\" '\\n' 'a 'b'"), "..ccccccccc\nccccccc...sssss.ssss....sss");
        assert_eq!(show(Language::Rust, "\"one\ntwo\" fn"), "ssss\nssss.kk");
        assert_eq!(show(Language::Python, "def f(): '''a\nb''' # c\n'open\nif"), "kkk......ssss\nssss.ccc\nsssss\nkk");
        assert_eq!(show(Language::C, "return 1.5f; 'a'"), "kkkkkk.nnnn..sss");
        assert_eq!(show(Language::Toml, "a = \"b\" # c"), "....sss.ccc");
        assert_eq!(show(Language::Markdown, "# Hi\nuse `it` now\n```\ncode\n```\nend"), "kkkk\n....ssss....\nsss\nssss\nsss\n...");
        assert_eq!(show(Language::of("/a/notes.txt"), "let 5"), ".....");
    }

    #[test]
    fn any_text_can_be_scanned() {
        let mut seed = 9u64;
        let signs: Vec<char> = "'\"`\\/*#a1 _.\u{645}E".chars().collect();
        for lang in [Language::Rust, Language::C, Language::Python, Language::Script, Language::Toml, Language::Shell, Language::Markdown] {
            let mut state = State::Code;
            for _ in 0..20_000 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let line: Vec<char> = (0..seed >> 60).map(|i| signs[(seed >> (3 * i + 8)) as usize % signs.len()]).collect();
                let mut last = 0;
                state = scan(lang, &line, state, |a, b, _| {
                    assert!(last <= a && a <= b && b <= line.len(), "{line:?}");
                    last = b;
                });
            }
        }
    }
}
