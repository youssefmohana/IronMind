//! The command language: turns text into a tree.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The text ends too early. More lines may complete it.
    Unfinished,
    Wrong(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Text, and whether it was quoted.
    Text(String, bool),
    /// Name, operator such as `:-` or `%`, its argument, and whether quoted.
    Var(String, &'static str, Word, bool),
    /// `$(...)`
    Command(String, bool),
    /// `$((...))`
    Math(String),
}

pub type Word = Vec<Part>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum To {
    /// `<`
    Input,
    /// `<<<`
    Text,
    Output,
    Append,
    /// Errors to a file: `2>`
    Errors,
    /// Errors to where the output goes: `2>&1`
    Merge,
}

#[derive(Clone, Debug)]
pub enum Node {
    Simple { assigns: Vec<(String, Word)>, words: Vec<Word> },
    /// Stages, and whether `!` turns the result around.
    Pipe(Vec<Node>, bool),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    List(Vec<Node>),
    /// `( ... )`: changes to variables and the folder end with it.
    Apart(Box<Node>),
    If(Vec<(Node, Node)>, Option<Box<Node>>),
    /// The last one tells whether this is `until`.
    While(Box<Node>, Box<Node>, bool),
    For(String, Vec<Word>, Box<Node>),
    Function(String, Rc<Node>),
    Redirect(Box<Node>, Vec<(To, Word)>),
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(Word),
    Op(&'static str),
    Redirect(To),
    End,
}

/// Deepest nesting, so that text cannot overflow the stack.
const DEPTH: usize = 24;
const RESERVED: [&str; 12] = ["then", "elif", "else", "fi", "do", "done", "}", "if", "while", "until", "for", "{"];

fn wrong<T>(text: impl Into<String>) -> Result<T, Error> {
    Err(Error::Wrong(text.into()))
}

pub fn is_name(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

struct Lexer<'a> {
    text: &'a [char],
    at: usize,
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.text.get(self.at + ahead).copied()
    }
    fn starts(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(i, c)| self.peek(i) == Some(c))
    }

    /// The text up to the matching `close`. Starts after the opening one.
    fn balanced(&mut self, open: char, close: char) -> Result<String, Error> {
        let (start, mut level) = (self.at, 1);
        let mut quote = None;
        while let Some(c) = self.peek(0) {
            self.at += 1;
            match (quote, c) {
                (Some('\''), '\'') | (Some('"'), '"') => quote = None,
                (Some('\''), _) => {}
                (_, '\\') => self.at += 1,
                (Some(_), _) => {}
                (None, '\'' | '"') => quote = Some(c),
                (None, _) if c == open => level += 1,
                (None, _) if c == close => {
                    level -= 1;
                    if level == 0 {
                        return Ok(self.text[start..self.at - 1].iter().collect());
                    }
                }
                _ => {}
            }
        }
        Err(Error::Unfinished)
    }

    /// What follows a dollar sign. `None` if the sign stands for itself.
    fn dollar(&mut self, quoted: bool) -> Result<Option<Part>, Error> {
        let plain = |name: String| Some(Part::Var(name, "", Vec::new(), quoted));
        match self.peek(0) {
            Some('(') if self.peek(1) == Some('(') => {
                self.at += 2;
                let text = self.balanced('(', ')')?;
                if self.peek(0) != Some(')') {
                    return if self.peek(0).is_none() { Err(Error::Unfinished) } else { wrong("'$((' needs '))'") };
                }
                self.at += 1;
                Ok(Some(Part::Math(text)))
            }
            Some('(') => {
                self.at += 1;
                Ok(Some(Part::Command(self.balanced('(', ')')?, quoted)))
            }
            Some('{') => {
                self.at += 1;
                let inside: Vec<char> = self.balanced('{', '}')?.chars().collect();
                if inside.first() == Some(&'#') && inside.len() > 1 {
                    return Ok(Some(Part::Var(inside[1..].iter().collect(), "length", Vec::new(), quoted)));
                }
                let special = inside.first().is_some_and(|c| "?#@*".contains(*c));
                let end = if special {
                    1
                } else {
                    inside.iter().position(|c| !c.is_ascii_alphanumeric() && *c != '_').unwrap_or(inside.len())
                };
                let name: String = inside[..end].iter().collect();
                let rest: String = inside[end..].iter().collect();
                if name.is_empty() {
                    return wrong("'${' needs a name");
                }
                for op in ["", ":-", ":+", "%%", "%", "##", "#"] {
                    if op.is_empty() && rest.is_empty() {
                        return Ok(plain(name));
                    }
                    if let (false, Some(argument)) = (op.is_empty(), rest.strip_prefix(op)) {
                        let argument = argument.chars().collect::<Vec<_>>();
                        let mut l = Lexer { text: &argument, at: 0 };
                        let mut word = Vec::new();
                        while l.at < argument.len() {
                            l.part(&mut word, &|_| false)?;
                        }
                        return Ok(Some(Part::Var(name, op, word, quoted)));
                    }
                }
                wrong(alloc::format!("'${{{name}{rest}}}' is not supported"))
            }
            Some(c) if c.is_ascii_digit() || "?#@*".contains(c) => {
                self.at += 1;
                Ok(plain(c.into()))
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let start = self.at;
                while self.peek(0).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                    self.at += 1;
                }
                Ok(plain(self.text[start..self.at].iter().collect()))
            }
            _ => Ok(None),
        }
    }

    /// Read one piece of a word. There must be at least one more character.
    fn part(&mut self, word: &mut Word, ends: &dyn Fn(char) -> bool) -> Result<(), Error> {
        let c = self.text[self.at];
        self.at += 1;
        match c {
            '\'' => {
                let start = self.at;
                while self.peek(0).ok_or(Error::Unfinished)? != '\'' {
                    self.at += 1;
                }
                word.push(Part::Text(self.text[start..self.at].iter().collect(), true));
                self.at += 1;
            }
            '"' => {
                let mut text = String::new();
                loop {
                    let c = self.peek(0).ok_or(Error::Unfinished)?;
                    self.at += 1;
                    match c {
                        '"' => break,
                        '\\' => {
                            let next = self.peek(0).ok_or(Error::Unfinished)?;
                            self.at += 1;
                            if !"\"\\$`\n".contains(next) {
                                text.push('\\');
                            }
                            if next != '\n' {
                                text.push(next);
                            }
                        }
                        '$' => match self.dollar(true)? {
                            Some(p) => {
                                word.push(Part::Text(core::mem::take(&mut text), true));
                                word.push(p);
                            }
                            None => text.push('$'),
                        },
                        '`' => {
                            word.push(Part::Text(core::mem::take(&mut text), true));
                            word.push(Part::Command(self.backticks()?, true));
                        }
                        c => text.push(c),
                    }
                }
                word.push(Part::Text(text, true));
            }
            '\\' => {
                let next = self.peek(0).ok_or(Error::Unfinished)?;
                self.at += 1;
                if next != '\n' {
                    word.push(Part::Text(next.into(), true));
                }
            }
            '$' => {
                let part = self.dollar(false)?;
                word.push(part.unwrap_or(Part::Text("$".into(), false)));
            }
            '`' => word.push(Part::Command(self.backticks()?, false)),
            _ => {
                let start = self.at - 1;
                while self.peek(0).is_some_and(|c| !"'\"\\$`".contains(c) && !ends(c)) {
                    self.at += 1;
                }
                word.push(Part::Text(self.text[start..self.at].iter().collect(), false));
            }
        }
        Ok(())
    }

    fn backticks(&mut self) -> Result<String, Error> {
        let start = self.at;
        while self.peek(0).ok_or(Error::Unfinished)? != '`' {
            self.at += 1;
        }
        self.at += 1;
        Ok(self.text[start..self.at - 1].iter().collect())
    }

    fn next(&mut self) -> Result<Token, Error> {
        loop {
            match self.peek(0) {
                None => return Ok(Token::End),
                Some(' ' | '\t' | '\r') => self.at += 1,
                Some('\\') if self.peek(1) == Some('\n') => self.at += 2,
                Some('#') => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                Some(_) => break,
            }
        }
        for (text, to) in [
            ("2>&1", To::Merge),
            ("2>", To::Errors),
            ("1>>", To::Append),
            ("1>", To::Output),
            ("<<<", To::Text),
            (">>", To::Append),
            (">", To::Output),
        ] {
            if self.starts(text) {
                self.at += text.len();
                return Ok(Token::Redirect(to));
            }
        }
        if self.starts("<<") {
            return wrong("'<<' is not supported, use '<<<' or a file");
        }
        if self.starts("<") {
            self.at += 1;
            return Ok(Token::Redirect(To::Input));
        }
        for op in ["&&", "||", ";", "|", "&", "(", ")", "\n"] {
            if self.starts(op) {
                self.at += op.len();
                return Ok(Token::Op(op));
            }
        }
        let mut word = Vec::new();
        let ends = |c: char| " \t\r\n;|&<>()".contains(c);
        while self.peek(0).is_some_and(|c| !ends(c)) {
            self.part(&mut word, &ends)?;
        }
        Ok(Token::Word(word))
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

pub fn parse(text: &str) -> Result<Node, Error> {
    let text: Vec<char> = text.chars().collect();
    let mut lexer = Lexer { text: &text, at: 0 };
    let mut tokens = Vec::new();
    loop {
        let t = lexer.next()?;
        let end = t == Token::End;
        tokens.push(t);
        if end {
            break;
        }
    }
    let mut p = Parser { tokens, at: 0, depth: 0 };
    let list = p.list()?;
    match p.peek() {
        Token::End => Ok(list),
        t => wrong(alloc::format!("unexpected {}", name_of(t))),
    }
}

fn name_of(t: &Token) -> String {
    match t {
        Token::Op("\n") => "end of line".into(),
        Token::Op(op) => alloc::format!("'{op}'"),
        Token::Redirect(_) => "'>' or '<'".into(),
        Token::End => "end".into(),
        Token::Word(w) => match w.first() {
            Some(Part::Text(t, _)) => alloc::format!("'{t}'"),
            _ => "word".into(),
        },
    }
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.at]
    }
    fn advance(&mut self) -> Token {
        let t = self.tokens[self.at].clone();
        self.at = (self.at + 1).min(self.tokens.len() - 1);
        t
    }
    /// The next token as a plain, unquoted word.
    fn plain(&self) -> Option<&str> {
        match self.peek() {
            Token::Word(w) => match w.as_slice() {
                [Part::Text(t, false)] => Some(t),
                _ => None,
            },
            _ => None,
        }
    }
    fn take(&mut self, word: &str) -> bool {
        let found = self.plain() == Some(word);
        if found {
            self.advance();
        }
        found
    }
    fn expect(&mut self, word: &str) -> Result<(), Error> {
        if self.take(word) {
            return Ok(());
        }
        match self.peek() {
            Token::End => Err(Error::Unfinished),
            t => wrong(alloc::format!("expected '{word}' before {}", name_of(t))),
        }
    }
    fn skip_lines(&mut self) {
        while *self.peek() == Token::Op("\n") {
            self.advance();
        }
    }

    fn list(&mut self) -> Result<Node, Error> {
        self.depth += 1;
        if self.depth > DEPTH {
            return wrong("this is nested too deeply");
        }
        let mut nodes = Vec::new();
        loop {
            while matches!(self.peek(), Token::Op("\n" | ";")) {
                self.advance();
            }
            let ends = matches!(self.plain(), Some("then" | "elif" | "else" | "fi" | "do" | "done" | "}"));
            if ends || matches!(self.peek(), Token::End | Token::Op(")")) {
                break;
            }
            nodes.push(self.chain()?);
            match self.peek() {
                Token::Op("&") => return wrong("'&' is not supported: use 'run' for jobs in the background"),
                Token::Op(";" | "\n" | ")") | Token::End => {}
                t => return wrong(alloc::format!("unexpected {}", name_of(t))),
            }
        }
        self.depth -= 1;
        Ok(Node::List(nodes))
    }

    fn chain(&mut self) -> Result<Node, Error> {
        let mut left = self.pipe()?;
        loop {
            let and = match self.peek() {
                Token::Op("&&") => true,
                Token::Op("||") => false,
                _ => return Ok(left),
            };
            self.advance();
            self.skip_lines();
            let right = Box::new(self.pipe()?);
            left = if and { Node::And(Box::new(left), right) } else { Node::Or(Box::new(left), right) };
        }
    }

    fn pipe(&mut self) -> Result<Node, Error> {
        let not = self.take("!");
        let mut stages = Vec::new();
        loop {
            stages.push(self.command()?);
            if *self.peek() != Token::Op("|") {
                break;
            }
            self.advance();
            self.skip_lines();
        }
        Ok(if stages.len() == 1 && !not { stages.remove(0) } else { Node::Pipe(stages, not) })
    }

    /// A list that must not be empty.
    fn body(&mut self) -> Result<Node, Error> {
        let list = self.list()?;
        match &list {
            Node::List(l) if l.is_empty() => match self.peek() {
                Token::End => Err(Error::Unfinished),
                t => wrong(alloc::format!("expected a command before {}", name_of(t))),
            },
            _ => Ok(list),
        }
    }

    fn block(&mut self) -> Result<Node, Error> {
        self.expect("do")?;
        let body = self.body()?;
        self.expect("done")?;
        Ok(body)
    }

    fn command(&mut self) -> Result<Node, Error> {
        let word = self.plain().map(String::from);
        let compound = match word.as_deref() {
            Some("if") => {
                self.advance();
                let mut branches = Vec::new();
                loop {
                    let condition = self.body()?;
                    self.expect("then")?;
                    branches.push((condition, self.body()?));
                    if !self.take("elif") {
                        break;
                    }
                }
                let other = if self.take("else") { Some(Box::new(self.body()?)) } else { None };
                self.expect("fi")?;
                Node::If(branches, other)
            }
            Some(w @ ("while" | "until")) => {
                let until = w == "until";
                self.advance();
                let condition = Box::new(self.body()?);
                Node::While(condition, Box::new(self.block()?), until)
            }
            Some("for") => {
                self.advance();
                let name = match self.advance() {
                    Token::Word(w) => match w.as_slice() {
                        [Part::Text(t, false)] if is_name(t) => t.clone(),
                        _ => return wrong("'for' needs a name"),
                    },
                    Token::End => return Err(Error::Unfinished),
                    _ => return wrong("'for' needs a name"),
                };
                let mut words = Vec::new();
                self.skip_lines();
                if self.take("in") {
                    while let Token::Word(w) = self.peek() {
                        words.push(w.clone());
                        self.advance();
                    }
                } else {
                    words.push(Vec::from([Part::Var("@".into(), "", Vec::new(), true)]));
                }
                while matches!(self.peek(), Token::Op(";" | "\n")) {
                    self.advance();
                }
                Node::For(name, words, Box::new(self.block()?))
            }
            Some("{") => {
                self.advance();
                let body = self.body()?;
                self.expect("}")?;
                body
            }
            Some(w) if RESERVED.contains(&w) => return wrong(alloc::format!("unexpected '{w}'")),
            _ if *self.peek() == Token::Op("(") => {
                self.advance();
                let body = self.body()?;
                match self.advance() {
                    Token::Op(")") => Node::Apart(Box::new(body)),
                    Token::End => return Err(Error::Unfinished),
                    t => return wrong(alloc::format!("expected ')' before {}", name_of(&t))),
                }
            }
            _ => return self.simple(),
        };
        let mut redirects = Vec::new();
        while let Token::Redirect(to) = *self.peek() {
            self.redirect(to, &mut redirects)?;
        }
        Ok(if redirects.is_empty() { compound } else { Node::Redirect(Box::new(compound), redirects) })
    }

    fn redirect(&mut self, to: To, list: &mut Vec<(To, Word)>) -> Result<(), Error> {
        self.advance();
        if to == To::Merge {
            list.push((to, Vec::new()));
            return Ok(());
        }
        match self.advance() {
            Token::Word(w) => list.push((to, w)),
            _ => return wrong("a file name is missing after '>' or '<'"),
        }
        Ok(())
    }

    fn simple(&mut self) -> Result<Node, Error> {
        let (mut assigns, mut words, mut redirects) = (Vec::new(), Vec::new(), Vec::new());
        loop {
            match self.peek() {
                Token::Redirect(to) => {
                    let to = *to;
                    self.redirect(to, &mut redirects)?;
                }
                Token::Word(w) => {
                    let w = w.clone();
                    self.advance();
                    match split_assign(&w) {
                        Some(a) if words.is_empty() => assigns.push(a),
                        _ => words.push(w),
                    }
                }
                Token::Op("(") if words.len() == 1 && assigns.is_empty() => {
                    // A function: name() { ... }
                    self.advance();
                    let name = match words[0].as_slice() {
                        [Part::Text(t, false)] if is_name(t) => t.clone(),
                        _ => return wrong("unexpected '('"),
                    };
                    if self.advance() != Token::Op(")") {
                        return wrong("unexpected '('");
                    }
                    self.skip_lines();
                    if *self.peek() == Token::End {
                        return Err(Error::Unfinished);
                    }
                    if self.plain() != Some("{") {
                        return wrong("a function needs '{'");
                    }
                    return Ok(Node::Function(name, Rc::new(self.command()?)));
                }
                t => {
                    if words.is_empty() && assigns.is_empty() && redirects.is_empty() {
                        return match t {
                            Token::End => Err(Error::Unfinished),
                            t => wrong(alloc::format!("unexpected {}", name_of(t))),
                        };
                    }
                    break;
                }
            }
        }
        let node = Node::Simple { assigns, words };
        Ok(if redirects.is_empty() { node } else { Node::Redirect(Box::new(node), redirects) })
    }
}

/// Split `name=value`.
fn split_assign(w: &Word) -> Option<(String, Word)> {
    let Some(Part::Text(first, false)) = w.first() else { return None };
    let (name, value) = first.split_once('=')?;
    if !is_name(name) {
        return None;
    }
    let mut rest = Vec::from([Part::Text(value.to_string(), false)]);
    rest.extend_from_slice(&w[1..]);
    Some((name.to_string(), rest))
}
