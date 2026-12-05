//! Bounded JSON parsing for the UART control stream.
use core::{fmt, str};

const MAX_NODES: usize = 512;
const MAX_DEPTH: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Object,
    Array,
    String,
    Number,
    Literal,
}

#[derive(Clone, Copy)]
struct Node {
    kind: Kind,
    start: u16,
    end: u16,
    next: u16,
}

impl Node {
    const EMPTY: Self = Self {
        kind: Kind::Literal,
        start: 0,
        end: 0,
        next: 0,
    };
}

pub struct Document {
    nodes: [Node; MAX_NODES],
}

impl Document {
    pub const fn new() -> Self {
        Self {
            nodes: [Node::EMPTY; MAX_NODES],
        }
    }

    pub fn parse<'a>(&'a mut self, text: &'a str) -> Result<Json<'a>, ()> {
        let mut parser = Parser {
            text,
            pos: 0,
            used: 0,
            nodes: &mut self.nodes,
        };
        parser.value(0)?;
        parser.space();
        if parser.pos != text.len() {
            return Err(());
        }
        let used = parser.used;
        Ok(Json {
            text,
            nodes: &self.nodes[..used],
        })
    }
}

#[derive(Clone, Copy)]
pub struct Json<'a> {
    text: &'a str,
    nodes: &'a [Node],
}

impl<'a> Json<'a> {
    pub fn kind(self, index: usize) -> Kind {
        self.nodes[index].kind
    }

    pub fn raw(self, index: usize) -> &'a str {
        let node = self.nodes[index];
        &self.text[node.start as usize..node.end as usize]
    }

    pub fn uint(self, index: usize) -> Option<u64> {
        if self.kind(index) != Kind::Number {
            return None;
        }
        self.raw(index).parse().ok()
    }

    pub fn text<const N: usize>(self, index: usize, max_chars: usize) -> Option<Text<N>> {
        if self.kind(index) != Kind::String {
            return None;
        }
        let mut output = Text::new();
        let mut count = 0;
        for c in string_chars(self.raw(index)) {
            count += 1;
            if count > max_chars {
                return None;
            }
            fmt::Write::write_char(&mut output, c.ok()?).ok()?;
        }
        (count != 0).then_some(output)
    }

    pub fn field(self, index: usize, name: &str) -> Option<usize> {
        self.fields(index)?
            .find_map(|(key, value)| self.key_is(key, name).then_some(value))
    }

    pub fn allows(self, index: usize, fields: &[&str]) -> bool {
        self.fields(index).is_some_and(|mut iter| {
            iter.all(|(key, _)| fields.iter().any(|name| self.key_is(key, name)))
        })
    }

    fn fields(self, index: usize) -> Option<impl Iterator<Item = (usize, usize)> + 'a> {
        if self.kind(index) != Kind::Object {
            return None;
        }
        let end = self.nodes[index].next as usize;
        let mut key = index + 1;
        Some(core::iter::from_fn(move || {
            if key == end {
                return None;
            }
            let pair = (key, key + 1);
            key = self.nodes[key + 1].next as usize;
            Some(pair)
        }))
    }

    fn key_is(self, key: usize, name: &str) -> bool {
        string_chars(self.raw(key)).eq(name.chars().map(Ok))
    }
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    used: usize,
    nodes: &'a mut [Node; MAX_NODES],
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.peek() != Some(byte) {
            return false;
        }
        self.pos += 1;
        true
    }

    fn expect(&mut self, byte: u8) -> Result<(), ()> {
        self.take(byte).then_some(()).ok_or(())
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<usize, ()> {
        if depth > MAX_DEPTH || self.used == MAX_NODES {
            return Err(());
        }
        self.space();
        let start = self.pos;
        let index = self.used;
        self.used += 1;
        let kind = match self.peek().ok_or(())? {
            b'{' => {
                self.container(index, depth, true)?;
                Kind::Object
            }
            b'[' => {
                self.container(index, depth, false)?;
                Kind::Array
            }
            b'"' => {
                self.string()?;
                Kind::String
            }
            b'-' | b'0'..=b'9' => {
                self.number()?;
                Kind::Number
            }
            b't' => {
                self.literal("true")?;
                Kind::Literal
            }
            b'f' => {
                self.literal("false")?;
                Kind::Literal
            }
            b'n' => {
                self.literal("null")?;
                Kind::Literal
            }
            _ => return Err(()),
        };
        self.nodes[index] = Node {
            kind,
            start: start as u16,
            end: self.pos as u16,
            next: self.used as u16,
        };
        Ok(index)
    }

    fn container(&mut self, index: usize, depth: usize, object: bool) -> Result<(), ()> {
        let end = if object { b'}' } else { b']' };
        self.pos += 1;
        self.space();
        if self.take(end) {
            return Ok(());
        }
        loop {
            self.space();
            if object {
                if self.peek() != Some(b'"') {
                    return Err(());
                }
                let key = self.value(depth + 1)?;
                let mut prev = index + 1;
                while prev < key {
                    if string_chars(self.raw(prev)).eq(string_chars(self.raw(key))) {
                        return Err(());
                    }
                    prev = self.nodes[prev + 1].next as usize;
                }
                self.space();
                self.expect(b':')?;
            }
            self.value(depth + 1)?;
            self.space();
            if self.take(end) {
                return Ok(());
            }
            self.expect(b',')?;
        }
    }

    fn raw(&self, index: usize) -> &str {
        let node = self.nodes[index];
        &self.text[node.start as usize..node.end as usize]
    }

    fn string(&mut self) -> Result<(), ()> {
        let start = self.pos;
        self.pos += 1;
        while let Some(byte) = self.peek() {
            self.pos += 1;
            match byte {
                b'"' => {
                    return string_chars(&self.text[start..self.pos])
                        .try_for_each(|c| c.map(|_| ()));
                }
                b'\\' => {
                    self.peek().ok_or(())?;
                    self.pos += 1;
                }
                0..=31 => return Err(()),
                _ => {}
            }
        }
        Err(())
    }

    fn literal(&mut self, value: &str) -> Result<(), ()> {
        if !self.text.as_bytes()[self.pos..].starts_with(value.as_bytes()) {
            return Err(());
        }
        self.pos += value.len();
        Ok(())
    }

    fn digits(&mut self) -> Result<(), ()> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        (self.pos > start).then_some(()).ok_or(())
    }

    fn number(&mut self) -> Result<(), ()> {
        self.take(b'-');
        if !self.take(b'0') {
            self.digits()?;
        }
        if self.take(b'.') {
            self.digits()?;
        }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'+') {
                self.take(b'-');
            }
            self.digits()?;
        }
        Ok(())
    }
}

fn string_chars(raw: &str) -> impl Iterator<Item = Result<char, ()>> + '_ {
    let mut chars = raw[1..raw.len() - 1].chars();
    core::iter::from_fn(move || {
        let ch = chars.next()?;
        Some(if ch == '\\' {
            escape(&mut chars)
        } else if ch <= '\u{1f}' {
            Err(())
        } else {
            Ok(ch)
        })
    })
}

fn escape(chars: &mut str::Chars<'_>) -> Result<char, ()> {
    Ok(match chars.next().ok_or(())? {
        ch @ ('"' | '\\' | '/') => ch,
        'b' => '\u{08}',
        'f' => '\u{0c}',
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'u' => {
            let high = hex4(chars)?;
            let scalar = if (0xd800..=0xdbff).contains(&high) {
                if chars.next() != Some('\\') || chars.next() != Some('u') {
                    return Err(());
                }
                let low = hex4(chars)?;
                if !(0xdc00..=0xdfff).contains(&low) {
                    return Err(());
                }
                0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)
            } else {
                high
            };
            char::from_u32(scalar).ok_or(())?
        }
        _ => return Err(()),
    })
}

fn hex4(chars: &mut str::Chars<'_>) -> Result<u32, ()> {
    let mut n = 0;
    for _ in 0..4 {
        n = (n << 4) | chars.next().and_then(|ch| ch.to_digit(16)).ok_or(())?;
    }
    Ok(n)
}

#[derive(Clone, Copy)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    pub const fn new() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }

    pub fn as_str(&self) -> &str {
        // Bytes are only appended through fmt::Write::write_str.
        unsafe { str::from_utf8_unchecked(&self.bytes[..self.len]) }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl<const N: usize> fmt::Write for Text<N> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > N - self.len {
            return Err(fmt::Error);
        }
        self.bytes[self.len..self.len + text.len()].copy_from_slice(text.as_bytes());
        self.len += text.len();
        Ok(())
    }
}

pub fn quote(text: &str, output: &mut impl fmt::Write) -> fmt::Result {
    output.write_char('"')?;
    for ch in text.chars() {
        match ch {
            '"' => output.write_str("\\\"")?,
            '\\' => output.write_str("\\\\")?,
            '\u{20}'..='\u{7e}' => output.write_char(ch)?,
            _ => {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    write!(output, "\\u{:04x}", *unit)?;
                }
            }
        }
    }
    output.write_char('"')
}
