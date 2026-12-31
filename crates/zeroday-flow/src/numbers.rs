//! Numbers that a program reads out of a file, a connection or bytes.

use zeroday_ast::{Kind, NodeId, Place, Project};

use crate::taint::{Function, Origin, Picked, Source};

/// What comes before the type in the name of a method or function that reads a number. The
/// first two are of `bytes::Buf`, `read_` of `byteorder` and `tokio::io::AsyncReadExt`, and
/// the others of `nom` and `winnow`.
const READS: &[&str] = &["get_", "try_get_", "read_", "be_", "le_"];

/// What can come after that and a type, for which byte is the first.
const ORDERS: &[&str] = &["_le", "_ne"];

const FROM_BYTES: &[&str] = &["from_be_bytes", "from_le_bytes", "from_ne_bytes"];

/// Whole numbers with what their type is called in Rust or in a name such as `read_uint`, and
/// how many bits they have without the one for the sign. `readers.rs` in `zeroday-ast` has the
/// same names with the type that a method gives.
const TYPES: &[(&str, u32)] = &[
    ("i128", 127),
    ("i16", 15),
    ("i24", 23),
    ("i32", 31),
    ("i48", 47),
    ("i64", 63),
    ("i8", 7),
    ("int", 63),
    ("int128", 127),
    ("isize", 63),
    ("u128", 128),
    ("u16", 16),
    ("u24", 24),
    ("u32", 32),
    ("u48", 48),
    ("u64", 64),
    ("u8", 8),
    ("uint", 64),
    ("uint128", 128),
    ("usize", 64),
];

/// The largest types that one part of a number has, as in `(high as u32) << 16`.
const PARTS: &[&str] = &["i16", "i8", "u16", "u8"];

/// Those that no function reads, because their size is different on each computer.
const OF_THE_COMPUTER: &[&str] = &["isize", "usize"];

/// Names of functions for numbers that take up more bytes if they are larger, and for how long
/// a value in MessagePack is.
const LENGTHS: &[&str] = &[
    // `rmp`
    "read_array_len",
    "read_bin_len",
    "read_data_i32",
    "read_data_i64",
    "read_data_u32",
    "read_data_u64",
    "read_map_len",
    "read_str_len",
    // `prost`, `integer_encoding`, `gimli`, `wasmparser`, `protobuf` and others
    "decode_leb128",
    "decode_length_delimiter",
    "decode_var",
    "decode_varint",
    "get_varint",
    "read_leb128",
    "read_raw_varint32",
    "read_raw_varint64",
    "read_uleb128",
    "read_var_u32",
    "read_var_u64",
    "read_varint",
    "read_varint32",
    "read_varint64",
    "read_varint_async",
];

/// More of those, with names that alone could be anything.
const FULL_NAMES: &[&str] = &[
    "leb128::read::signed",
    "leb128::read::unsigned",
    "unsigned_varint::decode::u128",
    "unsigned_varint::decode::u32",
    "unsigned_varint::decode::u64",
    "unsigned_varint::decode::usize",
];

/// Types of an input with bytes.
const BYTES: &[&str] = &["Bytes", "BytesMut", "Vec<u8>", "[u8;", "[u8]"];

/// Numbers that a program reads out of bytes. Made with [`numbers_read`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumbersRead {
    above: u128,
}

/// Every whole number that a program reads out of a file, a connection or bytes. Whoever made
/// those can choose it, so it can be 0, or larger than all the data.
///
/// That is what these give, whoever wrote them:
///
/// - `r.read_u32::<LE>()`, `s.read_u16().await` and `data.get_u8()`, as in `byteorder`, `tokio` and
///   `bytes`. The name decides, so a method of your own called `read_u32` counts too.
/// - `be_u32` and `le_u16`, as in `nom` and `winnow`
/// - `u32::from_be_bytes(..)`, `from_le_bytes` and `from_ne_bytes`
/// - functions such as `decode_varint` and `read_uleb128`
/// - `data[0] as usize`, if `data` is an input with bytes
/// - `(byte as u32) << 16`, if the `byte` has 8 or 16 bits, or a type that we do not know
///
/// It has no numbers out of a text, as in `line.parse::<u32>()`, and no `read_f32`.
///
/// ```
/// use zeroday_flow::{Taint, numbers_read, value_of};
/// use zeroday_ast::Place;
///
/// /// `sizes` is all code that says how much memory to use.
/// fn huge(sizes: Vec<Place>) -> Taint {
///     Taint::new()
///         .source(numbers_read().larger_than(u16::MAX.into()))
///         .sink(value_of(sizes))
/// }
/// # huge(Vec::new());
/// ```
pub fn numbers_read() -> NumbersRead {
    NumbersRead { above: 0 }
}

impl NumbersRead {
    /// Only those with a type that has larger numbers than this. `larger_than(u16::MAX.into())`
    /// leaves out a `read_u16`, because 65,535 bytes are not much memory, for example.
    pub fn larger_than(self, number: u128) -> Self {
        NumbersRead {
            above: self.above.max(number),
        }
    }

    /// All of them in a project.
    pub(crate) fn find(self, project: &Project) -> Source {
        // A project that reads no numbers is no mistake in the rule.
        let mut picked = Picked::new("numbers_read".to_owned(), false);
        for (file, code) in project.files() {
            for node in code.tree.nodes() {
                let place = Place { file, node };
                if largest(project, place).is_some_and(|largest| largest > self.above) {
                    picked.sure.insert(place);
                }
            }
        }
        Source(Origin::Function(Function::found(picked)))
    }
}

impl From<NumbersRead> for Source {
    fn from(numbers: NumbersRead) -> Self {
        Source(Origin::Numbers(numbers))
    }
}

/// The largest number of a type.
fn largest_of(ty: &str) -> Option<u128> {
    let (_, bits) = TYPES.iter().find(|(name, _)| *name == ty)?;
    Some(u128::MAX >> (128 - bits))
}

/// The largest number that some code can read. `None` if it reads none.
fn largest(project: &Project, code: Place) -> Option<u128> {
    let tree = &project.file(code.file).tree;
    let on = |node| Place { node, ..code };
    match *tree.kind(code.node) {
        Kind::Call { .. } => read_by(project, code).or_else(|| byte_of_input(project, code)),
        Kind::MethodCall {
            receiver,
            method,
            ref args,
            ..
        } => match (tree.text(method), &args[..]) {
            // `be_u32.parse_next(input)`
            ("parse_next", _) => read_by(project, on(receiver)),
            // `bytes.try_into().map(u32::from_be_bytes)`
            ("map", &[function]) => read_by(project, on(function)),
            _ => read_by(project, code),
        },
        Kind::Cast { .. } => byte_of_input(project, code),
        Kind::Binary { .. } => put_together(project, code),
        _ => None,
    }
}

/// The same for the name of a function or a call of it.
fn read_by(project: &Project, function: Place) -> Option<u128> {
    let tree = &project.file(function.file).tree;
    let name = match *tree.kind(function.node) {
        Kind::MethodCall { method, .. } => method,
        _ => tree.kind(tree.name_node(function.node)).name()?,
    };
    let name = tree.text(name);
    if FROM_BYTES.contains(&name) {
        let is_it = |ty: &str| project.is_named(function, &format!("{ty}::{name}"));
        let (ty, _) = TYPES.iter().find(|(ty, _)| is_it(ty))?;
        return largest_of(ty);
    }
    let is_full = |full: &&&str| {
        let last = full.rsplit("::").next();
        last == Some(name) && project.is_named(function, full)
    };
    if LENGTHS.contains(&name) || FULL_NAMES.iter().find(is_full).is_some() {
        return Some(u64::MAX.into());
    }
    let mut read = READS.iter().filter_map(|start| name.strip_prefix(start));
    read.find_map(|ty| {
        let ends = ORDERS.iter().find_map(|end| ty.strip_suffix(end));
        let ty = Some(ends.unwrap_or(ty)).filter(|ty| !OF_THE_COMPUTER.contains(ty))?;
        largest_of(ty)
    })
}

/// The same for code that puts a number together out of bytes, as in `(byte as u32) << shift`.
fn put_together(project: &Project, code: Place) -> Option<u128> {
    /// Two bytes in a large number are more often two small numbers.
    const LEAST_BITS: u32 = 16;

    let tree = &project.file(code.file).tree;
    let Kind::Binary { op, left, right } = *tree.kind(code.node) else {
        return None;
    };
    let bits = || written_number(tree.text(tree.node(right).span));
    if tree.text(op) != "<<" || bits().is_some_and(|bits| bits < LEAST_BITS) {
        return None;
    }
    let left = Place { node: left, ..code };
    // `let byte = r.read_u8()? as u64;`
    widened(project, left).or_else(|| widened(project, made_from(project, left)?))
}

/// The number in `16`, `0x10` and `16_u32`. `None` for a variable.
fn written_number(text: &str) -> Option<u32> {
    let digits = text.split(['i', 'u']).next()?.replace('_', "");
    let number = match digits.strip_prefix("0x") {
        Some(digits) => u32::from_str_radix(digits, 16),
        None => digits.parse(),
    };
    number.ok()
}

/// The largest number of the type in `byte as u32`. In `(shard as u64) << 32`, a `shard: u32`
/// is no byte of a number, and neither is a `bool` or an enum.
fn widened(project: &Project, code: Place) -> Option<u128> {
    let (largest, value) = turned(project, code)?;
    let ty = project.type_of(value);
    let is_part = ty.is_none_or(|ty| PARTS.contains(&ty.name.as_str()));
    Some(largest).filter(|&largest| is_part && largest > u16::MAX.into())
}

/// The largest number of the type in `x as u32` or `u32::from(x)`, and the `x`.
fn turned(project: &Project, code: Place) -> Option<(u128, Place)> {
    let tree = &project.file(code.file).tree;
    let (ty, value) = match *tree.kind(code.node) {
        Kind::Cast { value, .. } => (project.type_of(code)?.name, value),
        Kind::Call { ref args, .. } => {
            let &[value] = &args[..] else {
                return None;
            };
            let is_it = |ty: &str| project.is_named(code, &format!("{ty}::from"));
            let (ty, _) = TYPES.iter().find(|(ty, _)| is_it(ty))?;
            ((*ty).to_owned(), value)
        }
        _ => return None,
    };
    let value = Place {
        node: value,
        ..code
    };
    Some((largest_of(&ty)?, value))
}

/// The `b` in `let a = b` and `let Some(a) = b`, for a use of `a`.
fn made_from(project: &Project, variable: Place) -> Option<Place> {
    let file = project.file(variable.file);
    let created = file.names.created_at(file.names.variable(variable.node)?);
    let node = match *file.tree.kind(around_pattern(project, variable, created)?) {
        Kind::Let { value, .. } => value?,
        Kind::LetCondition { value, .. } => value,
        _ => return None,
    };
    Some(Place { node, ..variable })
}

/// The `let`, input, loop or arm around the name of a new variable.
fn around_pattern(project: &Project, variable: Place, created: NodeId) -> Option<NodeId> {
    let tree = &project.file(variable.file).tree;
    let is_part = |id: &NodeId| matches!(tree.kind(*id), Kind::Pattern { .. } | Kind::Named { .. });
    tree.around(created).find(|id| !is_part(id))
}

/// The same for a byte of an input as a number, such as `data[4] as usize`.
fn byte_of_input(project: &Project, code: Place) -> Option<u128> {
    let file = project.file(code.file);
    let tree = &file.tree;
    let (_, value) = turned(project, code)?;
    let Kind::Index { of, .. } = *tree.kind(value.node) else {
        return None;
    };
    let of = Place { node: of, ..code };
    let created = file.names.created_at(file.names.variable(of.node)?);
    let Kind::Param { ty: Some(ty), .. } = *tree.kind(around_pattern(project, of, created)?) else {
        return None;
    };
    let ty = tree.text(tree.node(ty).span);
    let has_bytes = BYTES.iter().any(|bytes| ty.contains(bytes));
    has_bytes.then_some(u8::MAX.into())
}
