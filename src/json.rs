//! Reads JSON, in which Synapse and THX keep what they know.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

/// How deep lists and objects may be nested, so that a broken file cannot use up the stack.
const DEEPEST: usize = 64;

impl Json {
    pub fn read(text: &str) -> Option<Self> {
        let mut reader = Reader { text, at: 0 };
        let value = reader.value(0)?;
        reader.skip_space();
        (reader.at == text.len()).then_some(value)
    }

    /// The value with this name. Anything else than an object has none.
    pub fn get(&self, name: &str) -> &Self {
        match self {
            Self::Object(values) => values.get(name).unwrap_or(&Self::Null),
            _ => &Self::Null,
        }
    }

    pub fn text(&self) -> Option<&str> {
        if let Self::Text(text) = self { Some(text) } else { None }
    }

    pub fn number(&self) -> Option<f64> {
        if let Self::Number(number) = self { Some(*number) } else { None }
    }

    pub fn is_true(&self) -> bool {
        *self == Self::Bool(true)
    }

    pub fn list(&self) -> &[Self] {
        if let Self::List(list) = self { list } else { &[] }
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn skip_space(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start_matches([' ', '\t', '\r', '\n']).len();
    }

    /// Goes past this text if it comes next.
    fn take(&mut self, what: &str) -> bool {
        self.skip_space();
        let is_next = self.rest().starts_with(what);
        if is_next {
            self.at += what.len();
        }
        is_next
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > DEEPEST {
            return None;
        }
        if self.take("null") {
            return Some(Json::Null);
        }
        if self.take("true") {
            return Some(Json::Bool(true));
        }
        if self.take("false") {
            return Some(Json::Bool(false));
        }
        if self.take("\"") {
            return self.string().map(Json::Text);
        }
        if self.take("[") {
            let mut list = Vec::new();
            if self.take("]") {
                return Some(Json::List(list));
            }
            loop {
                list.push(self.value(depth + 1)?);
                if self.take("]") {
                    return Some(Json::List(list));
                }
                self.take(",").then_some(())?;
            }
        }
        if self.take("{") {
            let mut values = BTreeMap::new();
            if self.take("}") {
                return Some(Json::Object(values));
            }
            loop {
                self.take("\"").then_some(())?;
                let name = self.string()?;
                self.take(":").then_some(())?;
                values.insert(name, self.value(depth + 1)?);
                if self.take("}") {
                    return Some(Json::Object(values));
                }
                self.take(",").then_some(())?;
            }
        }
        let is_part = |letter: char| letter.is_ascii_digit() || "+-.eE".contains(letter);
        let length = self.rest().find(|letter| !is_part(letter)).unwrap_or(self.rest().len());
        let number = self.rest()[..length].parse().ok()?;
        self.at += length;
        Some(Json::Number(number))
    }

    /// The rest of a string, after its first quotation mark.
    fn string(&mut self) -> Option<String> {
        let mut units: Vec<u16> = Vec::new();
        loop {
            let letter = self.rest().chars().next()?;
            self.at += letter.len_utf8();
            let plain = match letter {
                '"' => return Some(String::from_utf16_lossy(&units)),
                '\\' => {
                    let escaped = self.rest().chars().next()?;
                    self.at += escaped.len_utf8();
                    match escaped {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        // Letters outside the first 65536 come as two of these.
                        'u' => {
                            units.push(u16::from_str_radix(self.rest().get(..4)?, 16).ok()?);
                            self.at += 4;
                            continue;
                        }
                        same => same,
                    }
                }
                plain => plain,
            };
            units.extend_from_slice(plain.encode_utf16(&mut [0; 2]));
        }
    }
}
