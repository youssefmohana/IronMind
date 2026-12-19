//! Arithmetic: with fractions for the calculator and `bc`, and with whole
//! numbers for `$((...))`.

use alloc::format;
use alloc::string::{String, ToString};

struct Parser<'a> {
    rest: &'a [u8],
    depth: u32,
}

impl Parser<'_> {
    fn take(&mut self, options: &[u8]) -> Option<u8> {
        let c = *self.rest.first()?;
        options.contains(&c).then(|| {
            self.rest = &self.rest[1..];
            c
        })
    }
    fn sum(&mut self) -> Option<f64> {
        let mut a = self.product()?;
        while let Some(op) = self.take(b"+-") {
            let b = self.product()?;
            a = if op == b'+' { a + b } else { a - b };
        }
        Some(a)
    }
    fn product(&mut self) -> Option<f64> {
        let mut a = self.value()?;
        while let Some(op) = self.take(b"*/") {
            let b = self.value()?;
            a = if op == b'*' { a * b } else { a / b };
        }
        Some(a)
    }
    fn value(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 50 {
            return None;
        }
        let v = if self.take(b"-").is_some() {
            -self.value()?
        } else if self.take(b"(").is_some() {
            let v = self.sum()?;
            // Brackets at the end may be left out.
            if self.take(b")").is_none() && !self.rest.is_empty() {
                return None;
            }
            v
        } else {
            let end = self.rest.iter().position(|b| !b.is_ascii_digit() && *b != b'.').unwrap_or(self.rest.len());
            let (number, rest) = self.rest.split_at(end);
            self.rest = rest;
            core::str::from_utf8(number).ok()?.parse().ok()?
        };
        self.depth -= 1;
        Some(v)
    }
}

/// The value of an expression such as `2 * (3 - 0.5)`.
pub fn evaluate(text: &str) -> Option<f64> {
    let mut p = Parser { rest: text.as_bytes(), depth: 0 };
    let v = p.sum()?;
    p.rest.is_empty().then_some(v)
}

/// With up to 12 digits, so that 0.1 + 0.2 is 0.3.
pub fn show(v: f64) -> String {
    if !v.is_finite() {
        return "Cannot divide by zero".into();
    }
    if v == 0.0 {
        return "0".into();
    }
    let short = format!("{v:.11e}");
    let rounded: f64 = short.parse().unwrap_or(v);
    let plain = rounded.to_string();
    if plain.len() <= 18 {
        return plain;
    }
    let (number, power) = short.split_once('e').unwrap_or((&short, "0"));
    format!("{}e{power}", number.trim_end_matches('0').trim_end_matches('.'))
}

/// Whole numbers, as in C. Names stand for what `value` returns.
pub fn whole(text: &str, value: &dyn Fn(&str) -> i64) -> Result<i64, String> {
    let mut w = Whole { rest: text.trim_start(), value, depth: 0 };
    let v = w.binary(0)?;
    if w.rest.is_empty() {
        Ok(v)
    } else {
        Err(format!("'{}' is not expected in a calculation", w.rest.trim_end()))
    }
}

/// Operators, weakest first. Longer ones come before their beginnings.
const LEVELS: [&[&str]; 9] =
    [&["||"], &["&&"], &["|"], &["^"], &["&"], &["==", "!="], &["<=", ">=", "<", ">"], &["<<", ">>"], &["+", "-"]];

struct Whole<'a> {
    rest: &'a str,
    value: &'a dyn Fn(&str) -> i64,
    depth: u32,
}

impl Whole<'_> {
    fn take(&mut self, op: &str) -> bool {
        let Some(rest) = self.rest.strip_prefix(op) else { return false };
        // These belong to a longer operator.
        let longer = matches!(op, "|" | "&" | "*") && rest.starts_with(op)
            || matches!(op, "<" | ">") && rest.starts_with([op.as_bytes()[0] as char, '=']);
        if !longer {
            self.rest = rest.trim_start();
        }
        !longer
    }

    fn binary(&mut self, level: usize) -> Result<i64, String> {
        let Some(ops) = LEVELS.get(level) else { return self.product() };
        let mut a = self.binary(level + 1)?;
        while let Some(op) = ops.iter().find(|op| self.take(op)) {
            let b = self.binary(level + 1)?;
            a = match *op {
                "||" => (a != 0 || b != 0) as i64,
                "&&" => (a != 0 && b != 0) as i64,
                "|" => a | b,
                "^" => a ^ b,
                "&" => a & b,
                "==" => (a == b) as i64,
                "!=" => (a != b) as i64,
                "<=" => (a <= b) as i64,
                ">=" => (a >= b) as i64,
                "<" => (a < b) as i64,
                ">" => (a > b) as i64,
                "<<" => a.wrapping_shl(b as u32),
                ">>" => a.wrapping_shr(b as u32),
                "+" => a.wrapping_add(b),
                _ => a.wrapping_sub(b),
            };
        }
        Ok(a)
    }

    fn product(&mut self) -> Result<i64, String> {
        let mut a = self.power()?;
        loop {
            if self.take("*") {
                a = a.wrapping_mul(self.power()?);
            } else if self.rest.starts_with(['/', '%']) {
                let divide = self.take("/") || !self.take("%");
                let b = self.power()?;
                if b == 0 {
                    return Err("cannot divide by zero".into());
                }
                a = if divide { a.wrapping_div(b) } else { a.wrapping_rem(b) };
            } else {
                return Ok(a);
            }
        }
    }

    fn power(&mut self) -> Result<i64, String> {
        let a = self.unary()?;
        if self.take("**") {
            let b = self.power()?;
            return u32::try_from(b).map(|b| a.wrapping_pow(b)).map_err(|_| "the power is out of range".into());
        }
        Ok(a)
    }

    fn unary(&mut self) -> Result<i64, String> {
        self.depth += 1;
        if self.depth > 40 {
            return Err("the calculation is nested too deeply".into());
        }
        let v = if self.take("-") {
            self.unary()?.wrapping_neg()
        } else if self.take("+") {
            self.unary()?
        } else if self.take("!") {
            (self.unary()? == 0) as i64
        } else if self.take("~") {
            !self.unary()?
        } else if self.take("(") {
            let v = self.binary(0)?;
            if !self.take(")") {
                return Err("a ')' is missing".into());
            }
            v
        } else {
            let end = self.rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(self.rest.len());
            let (word, rest) = self.rest.split_at(end);
            self.rest = rest.trim_start();
            match word.as_bytes().first() {
                None if self.rest.is_empty() => return Err("the calculation is not complete".into()),
                None => return Err(format!("'{}' is not expected in a calculation", self.rest)),
                Some(b'0'..=b'9') => {
                    let parsed = match word.strip_prefix("0x") {
                        Some(hex) => i64::from_str_radix(hex, 16),
                        None => word.parse(),
                    };
                    parsed.map_err(|_| format!("'{word}' is not a whole number"))?
                }
                Some(_) => (self.value)(word),
            }
        };
        self.depth -= 1;
        Ok(v)
    }
}
