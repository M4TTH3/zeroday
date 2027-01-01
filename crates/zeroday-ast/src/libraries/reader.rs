//! Reads the type that a library file says a call gives, such as `<T> -> Option<T>`. The docs of
//! [`returns`](super::returns) say what can be in there.

use super::signature::{ALL, ITSELF, Inside, OWN, Signature};
use crate::std_types::USUAL;
use crate::ty::{FUTURE, ITERATOR, LIST, TUPLE, Type};

/// More short names, and what we call them.
const SHORT: &[(&str, &str)] = &[
    ("Entry", "Entry"),
    ("Future", FUTURE),
    ("Iterator", ITERATOR),
];

/// Reads the text about one call. `module` is what `self::` stands for. An error ends a sentence
/// such as "`get` cannot give `Option<T`, because ..".
pub(super) fn read(text: &str, module: Option<&str>) -> Result<Signature, String> {
    let (head, result) = match text.split_once("->") {
        Some((head, result)) => (Some(head), result),
        None => (None, text),
    };
    let mut reader = Reader {
        rest: head.unwrap_or_default(),
        module,
        names: Vec::new(),
        is_head: true,
    };
    let mut own = Inside::default();
    let mut written = Inside::default();
    let mut first = None;
    if head.is_some() {
        if reader.take_if(OWN) {
            own = reader.inside()?;
        }
        if reader.next() == "<" {
            written = reader.inside()?;
        }
        if reader.take_if("(") {
            first = Some(reader.ty()?);
            reader.expect(")")?;
        }
        reader.end()?;
    }
    reader.rest = result;
    reader.is_head = false;
    let result = reader.ty()?;
    reader.end()?;
    let is_used = |name: &str| result.with_parts().any(|ty| ty.parameter() == Some(name));
    match reader.names.iter().find(|name| !is_used(name)) {
        Some(name) => Err(format!("nothing uses `{name}`, so write `_` for it")),
        None => Ok(Signature {
            own,
            written,
            first,
            result,
        }),
    }
}

struct Reader<'t> {
    /// What we did not read yet.
    rest: &'t str,
    module: Option<&'t str>,
    /// The names in front of the `->`, such as `T`.
    names: Vec<&'t str>,
    /// Whether this is the part in front of the `->`.
    is_head: bool,
}

/// A bracket that still needs its end, and what is in it so far.
struct Open<'t> {
    name: &'t str,
    end: &'static str,
    is_lent: bool,
    parts: Vec<Type>,
}

impl<'t> Reader<'t> {
    /// The next word or sign. There is an empty one at the end.
    fn next(&self) -> &'t str {
        let rest = self.rest.trim_start();
        let is_in_word = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | ':');
        let length = match rest.find(|letter| !is_in_word(letter)) {
            Some(0) if rest.starts_with(ALL) => ALL.len(),
            Some(0) => rest.chars().next().map_or(0, char::len_utf8),
            Some(length) => length,
            None => rest.len(),
        };
        &rest[..length]
    }

    fn take(&mut self) -> &'t str {
        let next = self.next();
        self.rest = &self.rest.trim_start()[next.len()..];
        next
    }

    fn take_if(&mut self, wanted: &str) -> bool {
        let is_it = self.next() == wanted;
        if is_it {
            self.take();
        }
        is_it
    }

    fn expect(&mut self, wanted: &str) -> Result<(), String> {
        match self.take_if(wanted) {
            true => Ok(()),
            false => Err(format!("there should be a `{wanted}` {}", self.place())),
        }
    }

    fn end(&self) -> Result<(), String> {
        match self.next() {
            "" => Ok(()),
            _ => Err(format!("`{}` does not belong there", self.rest.trim())),
        }
    }

    /// Where we are, for an error.
    fn place(&self) -> String {
        match self.rest.trim() {
            "" if self.is_head => "before the `->`".to_owned(),
            "" => "at the end".to_owned(),
            rest => format!("at `{rest}`"),
        }
    }

    /// Something like `<K, V>` or `<.., V>`.
    fn inside(&mut self) -> Result<Inside, String> {
        self.expect("<")?;
        let is_end = self.take_if(ALL);
        if is_end {
            self.expect(",")?;
        }
        let mut types = vec![self.ty()?];
        while self.take_if(",") {
            types.push(self.ty()?);
        }
        self.expect(">")?;
        Ok(Inside { types, is_end })
    }

    /// One type with everything in it.
    fn ty(&mut self) -> Result<Type, String> {
        let mut open: Vec<Open> = Vec::new();
        loop {
            let mut is_lent = self.take_if("&");
            if is_lent {
                self.take_if("mut");
            }
            let place = self.place();
            let name = self.take();
            let end = match name {
                "(" => ")",
                "[" => "]",
                _ if self.take_if("<") => ">",
                _ => "",
            };
            let mut ty = match end {
                "" => self.named(name, Vec::new(), &place)?,
                ")" if self.take_if(end) => Type::new(TUPLE, Vec::new()),
                ">" if !self.is_head && self.take_if(ALL) => {
                    self.expect(end)?;
                    self.named(name, vec![parameter(ALL)], &place)?
                }
                _ => {
                    open.push(Open {
                        name,
                        end,
                        is_lent,
                        parts: Vec::new(),
                    });
                    continue;
                }
            };
            // What ends here can be the end of others too.
            loop {
                if is_lent {
                    ty = ty.lent();
                }
                let Some(mut around) = open.pop() else {
                    return Ok(ty);
                };
                around.parts.push(ty);
                if self.take_if(",") {
                    open.push(around);
                    break;
                }
                self.expect(around.end)?;
                is_lent = around.is_lent;
                ty = match (around.end, around.parts.len()) {
                    (">", _) => self.named(around.name, around.parts, &place)?,
                    ("]", 1) => Type::new(LIST, around.parts),
                    (")", 2..) => Type::new(TUPLE, around.parts),
                    (end, _) => return Err(format!("the number of types before `{end}` is wrong")),
                };
            }
        }
    }

    /// The type with this name, and with these types in it.
    fn named(&mut self, name: &'t str, args: Vec<Type>, place: &str) -> Result<Type, String> {
        let is_word = |part: &str| {
            part.starts_with(|first: char| first.is_alphabetic() || first == '_')
                && !part.contains(':')
        };
        if !name.split("::").all(is_word) {
            return Err(format!("there should be a type {place}"));
        }
        if let Some(name) = name.strip_prefix("self::") {
            let module = self.module.ok_or("nobody knows what `self::` is here")?;
            return Ok(Type::new(format!("{module}::{name}"), args));
        }
        if let Some((_, full)) = SHORT.iter().find(|(short, _)| *short == name) {
            return Ok(Type::new(*full, args));
        }
        let is_plain = args.is_empty();
        Ok(match name {
            "_" if is_plain => Type::unknown(),
            OWN if !self.is_head => Type::new(format!("<{OWN}>"), args),
            ITSELF if !self.is_head && is_plain => parameter(ITSELF),
            _ if name.contains("::") || USUAL.contains(&name) => Type::new(name, args),
            _ if self.is_head && is_plain => {
                self.names.push(name);
                parameter(name)
            }
            // Something like `Arc<T>`, wherever that `Arc` is from.
            _ if self.is_head => Type::new(name, args),
            _ if is_plain && self.names.contains(&name) => parameter(name),
            _ => {
                return Err(format!(
                    "nobody says what `{name}` is, and other types need their full name, such as `reqwest::Client`"
                ));
            }
        })
    }
}

fn parameter(name: &str) -> Type {
    Type::plain(&format!("<{name}>"))
}
