//! The messages of the THX service. They are Google's Protocol Buffers: numbered fields, of which this program changes
//! some and hands back the others as they came.

use crate::bytes::{Bytes, put_number};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message(Vec<(u32, Value)>);

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(u64),
    Eight([u8; 8]),
    /// A text, a message, or a list of numbers.
    Piece(Vec<u8>),
    Four([u8; 4]),
}

impl From<u32> for Value {
    fn from(number: u32) -> Self {
        Self::Number(number.into())
    }
}

impl From<bool> for Value {
    fn from(is_on: bool) -> Self {
        Self::Number(is_on.into())
    }
}

impl From<f64> for Value {
    fn from(number: f64) -> Self {
        Self::Eight(number.to_le_bytes())
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Piece(text.as_bytes().to_vec())
    }
}

impl From<&Message> for Value {
    fn from(message: &Message) -> Self {
        Self::Piece(message.write())
    }
}

impl From<&[f64]> for Value {
    fn from(numbers: &[f64]) -> Self {
        Self::Piece(numbers.iter().flat_map(|number| number.to_le_bytes()).collect())
    }
}

impl Message {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let (mut bytes, mut fields) = (Bytes(bytes), Vec::new());
        while !bytes.is_empty() {
            let tag = bytes.number()?;
            let value = match tag & 7 {
                0 => Value::Number(bytes.number()?),
                1 => Value::Eight(bytes.array()?),
                2 => Value::Piece(bytes.piece()?.to_vec()),
                5 => Value::Four(bytes.array()?),
                _ => return None,
            };
            fields.push((u32::try_from(tag >> 3).ok()?, value));
        }
        Some(Self(fields))
    }

    pub fn write(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (field, value) in &self.0 {
            let kind = match value {
                Value::Number(_) => 0,
                Value::Eight(_) => 1,
                Value::Piece(_) => 2,
                Value::Four(_) => 5,
            };
            put_number(&mut bytes, u64::from(*field) << 3 | kind);
            match value {
                Value::Number(number) => put_number(&mut bytes, *number),
                Value::Eight(content) => bytes.extend(content),
                Value::Piece(content) => {
                    put_number(&mut bytes, content.len() as u64);
                    bytes.extend(content);
                }
                Value::Four(content) => bytes.extend(content),
            }
        }
        bytes
    }

    /// The same message with this field, whatever it had there.
    pub fn with(mut self, field: u32, value: impl Into<Value>) -> Self {
        self.set(field, value);
        self
    }

    pub fn set(&mut self, field: u32, value: impl Into<Value>) {
        let value = value.into();
        // The first one keeps its place. A field that is not there means zero, no or nothing.
        match self.0.iter().position(|(other, _)| *other == field) {
            Some(place) => {
                self.0[place].1 = value;
                let mut index = 0;
                self.0.retain(|(other, _)| {
                    index += 1;
                    *other != field || index == place + 1
                });
            }
            None => self.0.push((field, value)),
        }
    }

    /// The last one counts, if there is more than one.
    fn get(&self, field: u32) -> Option<&Value> {
        self.0.iter().rev().find(|(other, _)| *other == field).map(|(_, value)| value)
    }

    pub fn number(&self, field: u32) -> u64 {
        if let Some(Value::Number(number)) = self.get(field) { *number } else { 0 }
    }

    pub fn is_on(&self, field: u32) -> bool {
        self.number(field) != 0
    }

    pub fn double(&self, field: u32) -> f64 {
        if let Some(Value::Eight(content)) = self.get(field) { f64::from_le_bytes(*content) } else { 0.0 }
    }

    pub fn text(&self, field: u32) -> String {
        if let Some(Value::Piece(text)) = self.get(field) {
            String::from_utf8_lossy(text).into_owned()
        } else {
            String::new()
        }
    }

    pub fn message(&self, field: u32) -> Option<Self> {
        if let Some(Value::Piece(content)) = self.get(field) { Self::read(content) } else { None }
    }

    /// A list of numbers, which may come in one piece or one by one.
    pub fn doubles(&self, field: u32) -> Vec<f64> {
        let mut numbers = Vec::new();
        for (_, value) in self.0.iter().filter(|(other, _)| *other == field) {
            match value {
                Value::Eight(content) => numbers.push(f64::from_le_bytes(*content)),
                Value::Piece(content) => {
                    numbers.extend(content.as_chunks::<8>().0.iter().map(|number| f64::from_le_bytes(*number)));
                }
                _ => {}
            }
        }
        numbers
    }
}
