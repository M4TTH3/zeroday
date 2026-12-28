//! The few parts of Protocol Buffers that SCIP uses.

use crate::Broken;

/// The value of a field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    Number(u64),
    /// A text, or a message with fields of its own.
    Bytes(&'a [u8]),
    /// A kind of number that SCIP does not use.
    Other,
}

/// Goes through the fields of a message, each with its number.
pub struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    pub fn of(message: &'a [u8]) -> Self {
        Fields { rest: message }
    }

    fn read(&mut self) -> Option<(u64, Value<'a>)> {
        let key = number(&mut self.rest)?;
        let value = match key & 7 {
            0 => Value::Number(number(&mut self.rest)?),
            1 => self.take(8).map(|_| Value::Other)?,
            2 => {
                let length = number(&mut self.rest)?;
                Value::Bytes(self.take(usize::try_from(length).ok()?)?)
            }
            5 => self.take(4).map(|_| Value::Other)?,
            _ => return None,
        };
        Some((key >> 3, value))
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.rest.split_at_checked(length)?;
        self.rest = rest;
        Some(taken)
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u64, Value<'a>), Broken>;

    /// Ends after the first error.
    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let field = self.read();
        if field.is_none() {
            self.rest = &[];
        }
        Some(field.ok_or(Broken))
    }
}

/// Adds the numbers of a field that can have many. They are in one text, or one by one.
pub fn numbers(value: Value, to: &mut Vec<u64>) -> Result<(), Broken> {
    match value {
        Value::Number(number) => to.push(number),
        Value::Bytes(mut rest) => {
            while !rest.is_empty() {
                to.push(number(&mut rest).ok_or(Broken)?);
            }
        }
        Value::Other => return Err(Broken),
    }
    Ok(())
}

/// Reads a number and moves on. Each byte has 7 bits of it, the lowest first, and says
/// whether there are more.
fn number(from: &mut &[u8]) -> Option<u64> {
    let mut result = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = from.split_first()?;
        *from = rest;
        result |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(result);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(bytes: &[u8]) -> Result<Vec<(u64, Value<'_>)>, Broken> {
        Fields::of(bytes).collect()
    }

    #[test]
    fn reads_fields() {
        let bytes = [
            0x08, 0x96, 0x01, 0x12, 0x02, b'h', b'i', 0x1d, 1, 2, 3, 4, 0x21, 1, 2, 3, 4, 5, 6, 7,
            8,
        ];
        let expected = [
            (1, Value::Number(150)),
            (2, Value::Bytes(b"hi")),
            (3, Value::Other),
            (4, Value::Other),
        ];
        assert_eq!(all(&bytes).unwrap(), expected);
        assert_eq!(all(&[]), Ok(vec![]));
    }

    #[test]
    fn broken_ones_are_an_error() {
        for bytes in [
            &[0x08][..],
            &[0x08, 0x80],
            &[0x12, 0x05, b'h'],
            &[
                0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
            ],
            &[0x0b],
            &[0x1d, 1],
            &[0xff; 20],
        ] {
            assert_eq!(all(bytes), Err(Broken), "{bytes:?}");
        }
    }

    #[test]
    fn many_numbers_can_be_written_in_two_ways() {
        let mut found = Vec::new();
        numbers(Value::Bytes(&[1, 0x96, 0x01]), &mut found).unwrap();
        numbers(Value::Number(7), &mut found).unwrap();
        assert_eq!(found, [1, 150, 7]);
        assert_eq!(numbers(Value::Bytes(&[0x80]), &mut found), Err(Broken));
    }
}
