//! JSON, just enough for the API and the settings file of the hub, and for Apple Home.
#![no_std]
#![forbid(unsafe_code)]

#[doc(hidden)]
pub extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::fmt::{self, Write};

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

/// `map! { "a": 1, "b": "x" }`
#[macro_export]
macro_rules! map {
    ($($k:literal : $v:expr),* $(,)?) => {
        $crate::Json::Map($crate::alloc::vec![$(($crate::alloc::string::String::from($k), $crate::Json::from($v))),*])
    };
}

macro_rules! from_num {
    ($($t:ty),*) => {$(impl From<$t> for Json { fn from(v: $t) -> Self { Json::Num(v as f64) } })*};
}
from_num!(u8, u16, u32, i32, u64, i64, usize, f64);
impl From<bool> for Json {
    fn from(v: bool) -> Self {
        Json::Bool(v)
    }
}
impl From<&str> for Json {
    fn from(v: &str) -> Self {
        Json::Str(v.into())
    }
}
impl From<String> for Json {
    fn from(v: String) -> Self {
        Json::Str(v)
    }
}
impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(v: Option<T>) -> Self {
        v.map_or(Json::Null, Into::into)
    }
}
impl<T: Into<Json>> From<Vec<T>> for Json {
    fn from(v: Vec<T>) -> Self {
        Json::List(v.into_iter().map(Into::into).collect())
    }
}

impl Json {
    pub fn get(&self, key: &str) -> &Json {
        match self {
            Json::Map(m) => m.iter().find(|(k, _)| k == key).map_or(&Json::Null, |(_, v)| v),
            _ => &Json::Null,
        }
    }
    pub fn str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }
    pub fn list(&self) -> &[Json] {
        if let Json::List(l) = self { l } else { &[] }
    }
    /// A whole number in the range of `T`.
    pub fn int<T: TryFrom<i64>>(&self) -> Option<T> {
        match self {
            Json::Num(n) if n.abs() < 9e15 && *n as i64 as f64 == *n => T::try_from(*n as i64).ok(),
            _ => None,
        }
    }

    pub fn parse(text: &str) -> Option<Json> {
        let mut p = Parser { rest: text };
        let v = p.value(0)?;
        p.space();
        p.rest.is_empty().then_some(v)
    }
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn join<T>(
            f: &mut fmt::Formatter,
            items: &[T],
            one: impl Fn(&mut fmt::Formatter, &T) -> fmt::Result,
        ) -> fmt::Result {
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    f.write_char(',')?;
                }
                one(f, x)?;
            }
            Ok(())
        }
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Num(n) if n.is_finite() => write!(f, "{n}"),
            Json::Num(_) => f.write_str("null"),
            Json::Str(s) => quote(f, s),
            Json::List(l) => {
                f.write_char('[')?;
                join(f, l, |f, x| write!(f, "{x}"))?;
                f.write_char(']')
            }
            Json::Map(m) => {
                f.write_char('{')?;
                join(f, m, |f, (k, v)| {
                    quote(f, k)?;
                    write!(f, ":{v}")
                })?;
                f.write_char('}')
            }
        }
    }
}

fn quote(f: &mut fmt::Formatter, s: &str) -> fmt::Result {
    f.write_char('"')?;
    for c in s.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            c if c < ' ' => write!(f, "\\u{:04x}", c as u32)?,
            c => f.write_char(c)?,
        }
    }
    f.write_char('"')
}

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\n', '\r', '\t']);
    }
    fn eat(&mut self, token: &str) -> Option<()> {
        self.space();
        self.rest = self.rest.strip_prefix(token)?;
        Some(())
    }
    fn value(&mut self, depth: u8) -> Option<Json> {
        if depth > 16 {
            return None;
        }
        self.space();
        match self.rest.chars().next()? {
            'n' => self.eat("null").map(|_| Json::Null),
            't' => self.eat("true").map(|_| Json::Bool(true)),
            'f' => self.eat("false").map(|_| Json::Bool(false)),
            '"' => self.string().map(Json::Str),
            '[' => self.items("[", "]", |p| p.value(depth + 1)).map(Json::List),
            '{' => self
                .items("{", "}", |p| {
                    p.space();
                    let k = p.string()?;
                    p.eat(":")?;
                    Some((k, p.value(depth + 1)?))
                })
                .map(Json::Map),
            _ => {
                let end = self
                    .rest
                    .find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'))
                    .unwrap_or(self.rest.len());
                let (num, rest) = self.rest.split_at(end);
                self.rest = rest;
                num.parse().ok().map(Json::Num)
            }
        }
    }
    fn items<T>(&mut self, open: &str, close: &str, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        self.eat(open)?;
        let mut out = Vec::new();
        if self.eat(close).is_some() {
            return Some(out);
        }
        loop {
            out.push(one(self)?);
            if self.eat(",").is_none() {
                return self.eat(close).map(|_| out);
            }
        }
    }
    fn string(&mut self) -> Option<String> {
        self.rest = self.rest.strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = self.rest.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &self.rest[i + 1..];
                    return Some(out);
                }
                '\\' => out.push(match chars.next()?.1 {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'u' => {
                        let mut unit = || (0..4).try_fold(0, |acc, _| Some(acc << 4 | chars.next()?.1.to_digit(16)?));
                        let hi = unit()?;
                        if (0xd800..0xdc00).contains(&hi) {
                            // The other half of a surrogate pair must follow.
                            let ('\\', 'u') = (chars.next()?.1, chars.next()?.1) else { return None };
                            let lo = (0..4).try_fold(0, |acc, _| Some(acc << 4 | chars.next()?.1.to_digit(16)?))?;
                            char::from_u32(0x10000 + ((hi - 0xd800) << 10) + lo.checked_sub(0xdc00)?)?
                        } else {
                            char::from_u32(hi)?
                        }
                    }
                    c @ ('"' | '\\' | '/') => c,
                    _ => return None,
                }),
                c if c < ' ' => return None,
                c => out.push(c),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn roundtrip() {
        let text = r#"{"a":[1,-2.5,null,true],"b":{"c":"x\"\\\u0001 ąę"}}"#;
        assert_eq!(Json::parse(text).unwrap().to_string(), text);
        assert_eq!(Json::parse(r#" "\ud83d\udd25\n" "#), Some("🔥\n".into()));
        assert_eq!(Json::parse("3").unwrap().int::<u8>(), Some(3));
        assert_eq!(Json::parse("300").unwrap().int::<u8>(), None);
    }

    #[test]
    fn rejects_garbage() {
        for bad in ["", "{", "[1,]", "{\"a\"}", "\"x", "1 2", "\"\\ud83d\"", "nul", "--1", "{a:1}"] {
            assert_eq!(Json::parse(bad), None, "{bad}");
        }
        assert_eq!(Json::parse(&"[".repeat(1000)), None);
    }
}
