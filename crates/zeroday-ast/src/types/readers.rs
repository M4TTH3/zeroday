//! The numbers that `byteorder`, `bytes` and `tokio` read, as in `r.read_u32::<LE>()?`.
//!
//! Each of them has a trait for everything with bytes in it. So it matters more that the code
//! uses the trait than what the type of `r` is.

use super::Search;
use crate::std_io::can_fail;
use crate::std_types::{self, future};
use crate::ty::{LIST, TUPLE, Type};
use crate::{Kind, NodeId, Place};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Library {
    Byteorder,
    Bytes,
    Tokio,
}

const LIBRARIES: [Library; 3] = [Library::Byteorder, Library::Bytes, Library::Tokio];

/// The types of `byteorder` that say which byte comes first, and their trait.
const ORDERS: &[&str] = &[
    "BE",
    "BigEndian",
    "ByteOrder",
    "LE",
    "LittleEndian",
    "NativeEndian",
    "NetworkEndian",
];

/// What a number is after it was read. Nothing has a `u24`, so that is a `u32`.
fn number(written: &str) -> Option<Type> {
    let name = match written {
        "f32" | "f64" | "i128" | "i16" | "i32" | "i64" | "i8" | "u128" | "u16" | "u32" | "u64"
        | "u8" => written,
        "i24" => "i32",
        "i48" | "int" => "i64",
        "int128" => "i128",
        "u24" => "u32",
        "u48" | "uint" => "u64",
        "uint128" => "u128",
        _ => return None,
    };
    Some(Type::plain(name))
}

/// How many inputs a method has that `number` knows, as the `3` in `data.get_uint(3)`.
fn count_inputs(method: &str) -> usize {
    let has_size = method
        .split('_')
        .any(|part| part.trim_end_matches("128").ends_with("int"));
    let is_writing = method.starts_with("put_") || method.starts_with("write_");
    usize::from(has_size) + usize::from(is_writing)
}

fn unit() -> Type {
    Type::new(TUPLE, Vec::new())
}

impl Library {
    /// The one with this trait, or with a module or type that leads to it.
    fn of(name: &str) -> Option<Self> {
        let (module, last) = name.rsplit_once("::")?;
        match (module.split("::").next()?, last) {
            ("byteorder", _) => Some(Library::Byteorder),
            ("tokio", "AsyncReadExt" | "AsyncWriteExt") => Some(Library::Tokio),
            // Many libraries have these from `bytes`.
            (_, "Buf" | "BufMut") | ("bytes", _) => Some(Library::Bytes),
            _ => None,
        }
    }

    /// The same if it has to be the trait, because without it nobody can use the methods.
    fn of_trait(name: &str) -> Option<Self> {
        const TRAITS: &[&str] = &[
            "AsyncReadExt",
            "AsyncWriteExt",
            "Buf",
            "BufMut",
            "ReadBytesExt",
            "WriteBytesExt",
        ];
        let last = name.rsplit("::").next()?;
        TRAITS.contains(&last).then(|| Self::of(name))?
    }

    /// The one that a `use` with a `*` after this brings.
    fn of_star(module: &str) -> Option<Self> {
        match module {
            "byteorder" => Some(Library::Byteorder),
            "bytes" | "bytes::buf" => Some(Library::Bytes),
            "tokio::io" => Some(Library::Tokio),
            _ => None,
        }
    }

    /// Whether a type of the standard library has the trait. A `HashMap` has none of them, so its
    /// `get_int` is one of somebody else.
    fn is_for(self, ty: &Type) -> bool {
        let is_bytes = |names| ty.name == LIST || ty.is_one_of(names);
        !std_types::stands_for_itself(ty)
            || match self {
                // Everything that is a `Read` or `Write`, and those are many.
                Library::Byteorder => true,
                Library::Bytes => is_bytes(&["Chain", "Cursor", "Take", "Vec", "VecDeque"]),
                Library::Tokio => is_bytes(&["Cursor", "Vec"]),
            }
    }

    /// What a method gives that has this name and `::<..>` or not.
    fn gives(self, method: &str, has_types: bool) -> Option<Type> {
        let (what, rest) = method.split_once('_')?;
        let without_order = |orders: &[&str]| {
            let mut ends = orders.iter().filter_map(|end| rest.strip_suffix(end));
            ends.next().unwrap_or(rest)
        };
        match (self, what) {
            (Library::Byteorder, "read" | "write") => {
                let given = number(rest)?;
                let is_one_byte = matches!(rest, "i8" | "u8");
                let given = if what == "read" { given } else { unit() };
                (has_types != is_one_byte).then(|| can_fail(given))
            }
            (Library::Tokio, "read" | "write") if !has_types => {
                let name = without_order(&["_le"]);
                let given = number(name).filter(|ty| ty.name == name)?;
                let given = if what == "read" { given } else { unit() };
                Some(future(can_fail(given)))
            }
            (Library::Bytes, "get" | "put" | "try") => {
                let name = without_order(&["_le", "_ne"]);
                let name = match what {
                    "try" => name.strip_prefix("get_")?,
                    _ => name,
                };
                let is_there =
                    !matches!(name, "i24" | "i48" | "int128" | "u24" | "u48" | "uint128");
                let given = number(name).filter(|_| is_there)?;
                let error = || Type::plain("bytes::TryGetError");
                Some(match what {
                    "get" => given,
                    "put" => unit(),
                    _ => Type::new("Result", vec![given, error()]),
                })
            }
            _ => None,
        }
    }
}

/// What the other methods of `Buf` and `BufMut` give, and those of `Bytes` and `BytesMut`.
fn of_buffer(owner: &Type, method: &str) -> Option<Type> {
    match method {
        "capacity" | "len" | "remaining" | "remaining_mut" => Some(Type::plain("usize")),
        "has_remaining" | "has_remaining_mut" | "is_empty" => Some(Type::plain("bool")),
        "chunk" => Some(Type::new(LIST, vec![Type::plain("u8")]).lent()),
        "copy_to_bytes" | "freeze" => Some(Type::plain("bytes::Bytes")),
        "slice" | "split" | "split_off" | "split_to" if !owner.name.ends_with("Buf") => {
            Some(owner.clone().owned())
        }
        "advance" | "extend_from_slice" | "put" | "put_bytes" | "put_slice" | "reserve"
        | "truncate" => Some(unit()),
        _ => None,
    }
}

impl Search<'_> {
    /// What a method of one of the libraries gives, if the code uses its trait.
    pub(super) fn read_by_library(
        &self,
        call: Place,
        owner: Option<&Type>,
        (method, types, args): (&str, &[NodeId], &[NodeId]),
    ) -> Option<Type> {
        let has_types = !types.is_empty();
        let given = LIBRARIES.map(|one| Some((one, one.gives(method, has_types)?)));
        let mut given: Vec<(Library, Type)> = given.into_iter().flatten().collect();
        let names = |library: Library| owner.is_some_and(|ty| self.is_of(call, ty, library));
        if given.is_empty() {
            let given = of_buffer(owner?, method)?;
            return names(Library::Bytes).then_some(given);
        }
        if args.len() != count_inputs(method) || self.project.some_trait_has(method) {
            return None;
        }
        // Without a type, `r` could be one of the project with its own `read_u32`.
        let file = self.project.file(call.file);
        let is_order = |name: &String| name.starts_with("byteorder::");
        let mut orders = types.iter().flat_map(|&ty| file.names.globals(ty));
        let has_order = orders.any(is_order);
        // Others have a `get_int("key")` too.
        let is_open = method.starts_with("get_") && count_inputs(method) > 0;
        let is_for = |library: Library| {
            let mut types = owner.into_iter().flat_map(Type::with_target);
            types.all(|ty| library.is_for(ty) && !(is_open && self.is_of_library(ty)))
        };
        given.retain(|&(library, _)| {
            has_order && library == Library::Byteorder
                || names(library)
                || owner.is_some() && is_for(library) && self.imports(call, library)
        });
        if given.len() > 1 {
            // Both have a `read_u8`.
            let is_async = |ty: &Type| ty.name.starts_with("tokio::");
            let is_async = owner.is_some_and(is_async);
            let is_std = owner.is_some_and(|ty| ty.name == LIST || ty.name.starts_with("std::"));
            given.retain(|&(library, _)| match library {
                Library::Byteorder => is_std,
                Library::Bytes => false,
                Library::Tokio => is_async,
            });
        }
        given.pop().map(|(_, ty)| ty)
    }

    /// The same for a function, as in `LittleEndian::read_u32(&data)` and `Buf::get_u8(&mut b)`.
    pub(super) fn read_by_function(&self, call: Place, name: &str) -> Option<Type> {
        let (owner, function) = name.rsplit_once("::")?;
        let of_order = || {
            let given = number(function.strip_prefix("read_")?);
            given.or_else(|| function.starts_with("write_").then(unit))
        };
        let is_order = |name: &str| {
            let last = name.strip_prefix("byteorder::");
            last.is_some_and(|last| ORDERS.contains(&last))
        };
        if is_order(owner) {
            return of_order();
        }
        if owner.starts_with('<') {
            // The `T` in `fn load<T: ByteOrder>(data: &[u8])`.
            let is_known = LIBRARIES
                .iter()
                .any(|one| one.gives(function, false).is_some())
                || function.starts_with("read_");
            let traits = is_known.then(|| self.project.needed_traits(call, owner))?;
            return traits.iter().any(|name| is_order(name)).then(of_order)?;
        }
        let library = Library::of(owner)?;
        let given = library.gives(function, true);
        given.or_else(|| library.gives(function, false))
    }

    /// Whether a type is of this library, or has its trait.
    fn is_of(&self, call: Place, ty: &Type, library: Library) -> bool {
        let is_it = |name: &str| Library::of(name) == Some(library);
        let mut traits = match ty.parameter() {
            Some(_) => self.project.needed_traits(call, &ty.name),
            None => Vec::new(),
        };
        traits.retain(|name| is_it(name));
        !traits.is_empty() || is_it(&ty.name) && self.is_of_others(ty)
    }

    /// Whether the file of a call imports the trait of a library.
    fn imports(&self, call: Place, library: Library) -> bool {
        let file = self.project.file(call.file);
        file.names.imports().iter().any(|&import| {
            let names = file.names.globals(import).iter();
            let mut names = names.filter(|name| !self.project.is_own(name));
            let mut stars = file.names.brings.get(&import).into_iter().flatten();
            let is_star = |name: &String| Library::of_star(name) == Some(library);
            match file.tree.kind(import) {
                Kind::Import { star: true, .. } => names.any(is_star) || stars.any(is_star),
                _ => names.any(|name| Library::of_trait(name) == Some(library)),
            }
        })
    }
}
