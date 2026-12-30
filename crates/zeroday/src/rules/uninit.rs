use zeroday_sdk::{Code, Findings, Kind, Plugin, ProjectCx, Type};

use super::LONG;

/// Reports memory that nobody wrote to yet, if code of the caller gets it. This happens with
/// `set_len` or `slice::from_raw_parts_mut` after `Vec::with_capacity`, or with
/// `MaybeUninit::uninit().assume_init()`, and then a `reader.read_exact(&mut buf)` or a
/// `fill(&mut buf)`. The caller decides what `reader` is, so its `read` can look at the memory
/// first, which can have old secrets in it. Safe code must never see such memory, because Rust
/// can then do anything.
///
/// To fix it, fill the memory first, as in `vec![0; len]` or `buf.resize(len, 0)`. To read
/// into a new `Vec`, use `reader.take(len).read_to_end(&mut buf)`.
///
/// It follows the memory up to the first place that uses it, inside of one function or after a
/// call of one such as `make_room(&mut buf, len)`. A reader with a known type, such as a
/// `File`, is not reported, since that one only writes.
///
/// It misses
/// - a list that had the room before the function started, as in a `set_len` without a
///   `reserve`,
/// - memory that a function of the project returns, or gets and then passes on,
/// - a `MaybeUninit` in a variable of its own,
/// - a reader whose type we cannot see, such as the `this.reader` after
///   `let this = &mut *self`,
/// - a `T` that is dropped, or returned, before anything wrote to it.
pub struct UninitializedMemory;

const MESSAGE: &str = "this gets memory that nobody wrote to yet, and the caller picks the code \
                       that runs here. That can look at old data in there, or not fill all of \
                       it, and safe code must never see such memory. Fill it first, for example \
                       with `vec![0; len]` or `resize`";

/// Calls that say that some memory has values in it, without a check.
const STARTS: &[&str] = &[
    "assume_init",
    "from_raw_parts_mut",
    "set_len",
    "uninitialized",
];

/// Methods that make room and leave the new memory as it was.
const RESERVES: &[&str] = &[
    "grow",
    "reserve",
    "reserve_exact",
    "try_grow",
    "try_reserve",
    "try_reserve_exact",
];

/// Lists that have room from the start, next to every `with_capacity`.
const EMPTY: &[&str] = &["ArrayVec::new", "SmallVec::new"];

/// Methods that say something about a list, or make it shorter.
const HARMLESS: &[&str] = &["capacity", "clear", "is_empty", "len", "truncate"];

/// These give the same memory in another way.
const SAME: &[&str] = &[
    "add",
    "as_mut",
    "as_mut_ptr",
    "as_mut_slice",
    "borrow_mut",
    "by_ref",
    "cast",
    "deref_mut",
    "get_mut",
    "offset",
    "unwrap",
];

/// Methods and functions that give a reader which reads from the one that they got.
const ADAPTERS: &[&str] = &[
    "as_mut",
    "as_pin_mut",
    "borrow_mut",
    "by_ref",
    "chain",
    "deref_mut",
    "expect",
    "get_mut",
    "inner_mut",
    "lock",
    "take",
    "unwrap",
    "write",
];
const WRAPS: &[&str] = &[
    "BufReader::new",
    "Box::new",
    "Pin::new",
    "Pin::new_unchecked",
];

/// Traits with methods that write to the memory they get.
const READS: &[&str] = &[
    "AsyncBufRead",
    "AsyncRead",
    "AsyncReadExt",
    "Buf",
    "BufRead",
    "Read",
];

/// Where these are from. A project can have a type of its own that is called `Read`.
const READ_CRATES: &[&str] = &[
    "bytes",
    "futures",
    "futures_io",
    "futures_util",
    "std",
    "tokio",
];

/// Types that only pass on what is done with the first type in them.
const HOLDERS: &[&str] = &[
    "Arc",
    "Box",
    "BufReader",
    "Cell",
    "Chain",
    "Mutex",
    "MutexGuard",
    "Option",
    "OwnedMutexGuard",
    "Pin",
    "Rc",
    "RefCell",
    "RefMut",
    "RwLock",
    "RwLockWriteGuard",
    "Take",
];

/// How many variables in a row it follows.
const MAX_STEPS: usize = 10;

impl Plugin for UninitializedMemory {
    fn id(&self) -> &'static str {
        "uninitialized-memory"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        // For an `unsafe fn`, the caller has to be right about what it gives.
        let is_seen = |code: &Code| {
            let function = code.function();
            function.is_some_and(|it| !it.is_unsafe() && it.text().len() <= LONG)
        };
        for start in cx.find(|code| STARTS.contains(&code.name())) {
            if !is_seen(&start) {
                continue;
            }
            let after = uninit_after(start, cx).unwrap_or_default();
            let memory = uninit(start).into_iter().chain(after).filter(is_seen);
            for call in memory
                .filter_map(given_to)
                .filter(|call| gives_to_caller(*call))
            {
                out.report(call, MESSAGE);
            }
        }
    }
}

/// The list, if a `set_len` says that there are values in room that was just made.
fn new_list(set_len: Code) -> Option<Code> {
    let list = set_len.receiver().filter(|_| set_len.name() == "set_len")?;
    let is_it = set_len.args().len() == 1 && set_len.args()[0].text() != "0";
    // The one of a `File` is safe.
    (is_it && is_in_unsafe(set_len) && is_new(list, set_len)).then_some(list)
}

/// The first code that has memory which nobody wrote to, if a call says that there are values
/// in it.
fn uninit(call: Code) -> Option<Code> {
    match (call.name(), call.receiver()) {
        ("set_len", Some(_)) => next_use(new_list(call)?, call),
        ("from_raw_parts_mut", None) => {
            let args = call.args();
            let [start, len] = args[..] else {
                return None;
            };
            let pointer = start.inside().find(|code| code.name() == "as_mut_ptr")?;
            // The first `list.len()` values are there.
            let is_call = |code: Code, name| code.receiver().is_some() && code.name() == name;
            let asks = |name| len.inside().any(|code| is_call(code, name));
            let is_it = (!asks("len") || asks("capacity")) && is_new(pointer.receiver()?, call);
            is_it.then_some(call)
        }
        ("assume_init", Some(from)) => {
            let is_it = matches!(from.kind(), Kind::Call { .. });
            (is_it && from.is_named("MaybeUninit::uninit")).then_some(call)
        }
        ("uninitialized", None) => call.is_named("std::mem::uninitialized").then_some(call),
        _ => None,
    }
}

/// The same after each call of a function such as `make_room(list, len)`, if a `set_len` in it
/// leaves an input with such memory.
fn uninit_after<'a>(start: Code<'a>, cx: &ProjectCx<'a>) -> Option<Vec<Code<'a>>> {
    let list = new_list(start).filter(|list| next_use(*list, start).is_none())?;
    let (input, function) = (list.created_by()?, start.function()?);
    let Kind::Function { params, .. } = function.kind() else {
        return None;
    };
    // From the end, since a `self` is not always one of the `args`.
    let mut params = params.iter().rev();
    let number = params.position(|&param| function.at(param) == input)?;
    let calls = cx.sure_callers(function).into_iter();
    let after = calls.filter_map(|call| {
        let given = call.args().into_iter().rev().nth(number)?;
        let list = match given.kind() {
            Kind::Borrow { value, .. } => given.at(*value),
            _ => given,
        };
        next_use(list, call)
    });
    Some(after.collect())
}

fn is_in_unsafe(code: Code) -> bool {
    let is_it = |around: Code| matches!(around.kind(), Kind::Other { name: "unsafe", .. });
    code.around().any(is_it)
}

/// Every place in the function that names the same variable or field, from top to bottom.
fn names_of(named: Code) -> impl DoubleEndedIterator<Item = Code> {
    let function = named.function().into_iter();
    let mut names: Vec<Code> = function.flat_map(Code::inside).collect();
    names.retain(|code| {
        matches!(code.kind(), Kind::Path { .. } | Kind::Field { .. })
            && code.text() == named.text()
            && code.created_by() == named.created_by()
    });
    names.into_iter()
}

/// The method that is called on some code.
fn method_on<'a>(code: Code<'a>) -> Option<&'a str> {
    let call = code.parent()?;
    (call.receiver() == Some(code)).then(|| call.name())
}

/// Whether the room in a list was just made at some call, and nothing had a chance to write
/// to it.
fn is_new(list: Code, at: Code) -> bool {
    for name in names_of(list)
        .rev()
        .filter(|name| name.is_written_before(at))
    {
        // The `list` in `list.set_len(..)` itself.
        if name == list {
            continue;
        }
        match method_on(name) {
            Some(method) if RESERVES.contains(&method) => return true,
            Some(method) if HARMLESS.contains(&method) => {}
            _ => return false,
        }
    }
    let Some(Kind::Let {
        value: Some(value), ..
    }) = list.created_by().map(Code::kind)
    else {
        return false;
    };
    let value = list.at(*value);
    matches!(value.kind(), Kind::Call { .. })
        && (value.name().contains("with_capacity") || EMPTY.iter().any(|name| value.is_named(name)))
}

/// The first place after some code that does something with the values in a variable or field.
fn next_use<'a>(named: Code<'a>, after: Code<'a>) -> Option<Code<'a>> {
    // Everything is fine in a list of `MaybeUninit`.
    let is_type = |code: &Code| matches!(code.kind(), Kind::NamedType { .. });
    let mut types = named
        .created_by()
        .into_iter()
        .flat_map(Code::inside)
        .filter(is_type);
    if types.any(|ty| ty.name() == "MaybeUninit") {
        return None;
    }
    let mut names = names_of(named).filter(|name| after.is_written_before(*name));
    names.find(|name| !matches!(method_on(*name), Some("capacity" | "is_empty" | "len")))
}

/// The first call that gets some memory, also under another name.
fn given_to(mut memory: Code) -> Option<Code> {
    for _ in 0..MAX_STEPS {
        // Goes from `buf` to all of `&mut buf[..]`.
        while let Some(around) = memory.parent().filter(|around| is_same(*around, memory)) {
            memory = around;
        }
        let around = memory.parent()?;
        match around.kind() {
            Kind::Let { pattern, .. } => memory = next_use(around.at(*pattern), around)?,
            _ => return around.args().contains(&memory).then_some(around),
        }
    }
    None
}

/// Whether some code gives the memory in a part of it.
fn is_same(code: Code, memory: Code) -> bool {
    match code.kind() {
        Kind::Borrow { .. } | Kind::Unary { .. } | Kind::Block { .. } | Kind::Cast { .. } => true,
        Kind::Other { name: "unsafe", .. } => true,
        Kind::Index { of, .. } => code.at(*of) == memory,
        Kind::MethodCall { .. } => code.receiver() == Some(memory) && SAME.contains(&code.name()),
        Kind::Call { .. } => {
            code.name() == "from_raw_parts_mut" && code.args().first() == Some(&memory)
                || code.is_named("ReadBuf::new")
        }
        _ => false,
    }
}

/// Whether the caller of a function decides what a call in it does.
fn gives_to_caller(call: Code) -> bool {
    let Kind::Call { callee, .. } = call.kind() else {
        return call.receiver().is_some_and(is_of_caller);
    };
    let callee = call.at(*callee);
    // `fill(&mut buf)` for an input `fill`.
    let is_input = |by: Code| matches!(by.kind(), Kind::Param { ty: Some(_), .. });
    if let Some(by) = callee.created_by() {
        return is_input(by);
    }
    // `Read::read_exact(reader, &mut buf)`
    let mut names = callee.text().rsplit("::");
    let is_method = names.nth(1).is_some_and(|name| READS.contains(&name));
    is_method && call.args().first().copied().is_some_and(is_of_caller) || is_of_caller(callee)
}

/// Whether the caller decides which type a value has, as for a `reader: R` or a `&mut dyn Read`.
fn is_of_caller(mut code: Code) -> bool {
    for _ in 0..MAX_STEPS {
        if code.type_of().is_some_and(|ty| is_open(&ty)) {
            return true;
        }
        code = match code.kind() {
            Kind::Borrow { value, .. }
            | Kind::Unary { value, .. }
            | Kind::OrReturn { value }
            | Kind::Await { value } => code.at(*value),
            Kind::MethodCall { receiver, .. } if ADAPTERS.contains(&code.name()) => {
                code.at(*receiver)
            }
            Kind::Call { args, .. } if WRAPS.iter().any(|name| code.is_named(name)) => {
                match args.first() {
                    Some(&first) => code.at(first),
                    None => return false,
                }
            }
            Kind::Path { .. } => {
                let Some(by) = code.created_by() else {
                    return false;
                };
                match by.kind() {
                    Kind::Let {
                        value: Some(value), ..
                    } => by.at(*value),
                    Kind::Param { ty: Some(ty), .. } => return by.at(*ty).inside().any(is_any),
                    // The `self` of a trait can be everything.
                    _ => return code.text() == "self" && code.around().any(is_trait),
                }
            }
            _ => return false,
        };
    }
    false
}

/// Whether it is an `impl Read` or `dyn Read`.
fn is_any(ty: Code) -> bool {
    matches!(
        ty.kind(),
        Kind::Other {
            name: "dyn" | "impl",
            ..
        }
    )
}

fn is_trait(code: Code) -> bool {
    matches!(code.kind(), Kind::Interface { .. })
}

/// Whether a type is up to the caller, or something like a `Box` with such a type.
fn is_open(mut ty: &Type) -> bool {
    loop {
        let mut names = ty.name.split("::");
        let is_known = names.next().is_some_and(|name| READ_CRATES.contains(&name));
        let name = ty.name.rsplit("::").next().unwrap_or_default();
        // A `dyn Read` has the name of the trait.
        if ty.parameter().is_some() || is_known && READS.contains(&name) {
            return true;
        }
        match ty.args.first() {
            Some(inside) if HOLDERS.contains(&name) => ty = inside,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    fn finds(code: &str, count: usize) {
        check(UninitializedMemory)
            .file("src/lib.rs", code)
            .finds(count);
    }

    /// A function with a reader of the caller.
    fn reads(body: &str) -> String {
        format!("pub fn f<R: Read>(reader: &mut R, len: usize) -> io::Result<()> {{ {body} }}")
    }

    #[test]
    fn finds_a_new_list_for_a_reader() {
        let new = "let mut buf = Vec::with_capacity(len); unsafe { buf.set_len(len) };";
        for read in [
            "reader.read_exact(&mut buf)?;",
            "reader.read(&mut buf[4..])?;",
            "reader.by_ref().take(9).read(buf.as_mut_slice())?;",
            "BufReader::new(reader).read(&mut buf)?;",
            "let mut reader = BufReader::new(reader); reader.read(&mut buf)?;",
            "Read::read_exact(reader, &mut buf)?;",
            "let part = &mut buf[..2]; log(len); reader.read_exact(part)?;",
            "reader.read(unsafe { &mut *buf })?;",
            "let mut buf = ReadBuf::new(&mut buf); reader.poll_read(cx, &mut buf);",
        ] {
            finds(&reads(&format!("{new} {read}")), 1);
        }
        let inner =
            "let mut buf = { let mut v = Vec::with_capacity(len); unsafe { v.set_len(len) }; v };
            reader.copy_to_slice(&mut buf);";
        finds(&reads(inner), 1);
    }

    #[test]
    fn finds_a_pointer_to_new_memory() {
        let read = |list: &str, part: &str| {
            let part = format!("slice::from_raw_parts_mut({part})");
            let read = format!("reader.read_exact(unsafe {{ {part} }})?;");
            let let_first = format!("let part = unsafe {{ {part} }}; reader.read_exact(part)?;");
            [read, let_first].map(|read| reads(&format!("{list} {read} unsafe {{ v.set_len(9) }}")))
        };
        let room = "let mut v = Vec::<u32>::with_capacity(len);";
        let more = "let mut v = Vec::new(); v.reserve(len);";
        let set = "let mut v = Vec::with_capacity(len); unsafe { v.set_len(len) };";
        for (list, part) in [
            (room, "v.as_mut_ptr() as *mut u8, len * 4"),
            (more, "v.as_mut_ptr().cast(), len"),
            (more, "v.as_mut_ptr().add(v.len()), v.capacity() - v.len()"),
            (set, "v.as_mut_ptr() as *mut u8, v.len() * 4"),
        ] {
            read(list, part).iter().for_each(|code| finds(code, 1));
        }
        for (list, part) in [
            ("let mut v = vec![0; len];", "v.as_mut_ptr(), len"),
            ("let mut v = Page::new();", "v.as_mut_ptr(), len"),
            ("let mut v = [0; 9];", "v.as_mut_ptr(), 9"),
            (&format!("{room} v.resize(len, 0);"), "v.as_mut_ptr(), len"),
            (more, "v.as_mut_ptr(), v.len()"),
        ] {
            read(list, part).iter().for_each(|code| finds(code, 0));
        }
    }

    #[test]
    fn finds_more_room_in_an_old_list() {
        let code = "pub fn f(reader: &mut impl Read, buf: &mut Vec<u8>) {
            buf.clear();
            buf.reserve(9);
            unsafe { buf.set_len(9); }
            reader.read_exact(buf)
        }";
        finds(code, 1);
        finds(&code.replace("buf.reserve(9);", ""), 0);
        finds(&code.replace("buf.reserve(9);", "buf.resize(9, 0);"), 0);
        let code = "pub struct A<R> { reader: Option<R>, buf: Vec<u8> }
            impl<R: Read> A<R> { fn fill(&mut self) {
                self.buf.reserve(9);
                unsafe { self.buf.set_len(9); }
                self.reader.as_mut().unwrap().read(&mut self.buf)
            } }";
        finds(code, 1);
        finds(&code.replace("Option<R>", "Option<File>"), 0);
        let any = code.replace("Option<R>", "Option<Box<dyn Read>>");
        finds(&format!("use std::io::Read; {any}"), 1);
        // This one is not the trait.
        let own = code.replace("Option<R>", "Option<Read>");
        finds(&format!("struct Read; {own}"), 0);
    }

    #[test]
    fn finds_what_a_function_leaves() {
        let code = |body: &str, call: &str| {
            format!(
                "struct Room; impl Room {{ fn make(&self, buf: &mut Vec<u8>, len: usize) {{ {body} }} }}
                fn make(buf: &mut Vec<u8>, len: usize) {{ {body} }}
                {}",
                reads(&format!("{call} reader.read_exact(&mut buf)"))
            )
        };
        let body = "buf.clear(); buf.reserve(len); unsafe { buf.set_len(len) }";
        finds(&code(body, "make(&mut buf, len);"), 1);
        finds(
            &code(body, "let room: Room = room(); room.make(buf, len);"),
            1,
        );
        finds(&code(body, "make(&mut other, len);"), 0);
        finds(&code(body, "make(&mut buf, len); buf.fill(0);"), 0);
        finds(
            &code(
                &body.replace("set_len(len)", "set_len(0)"),
                "make(&mut buf, len);",
            ),
            0,
        );
        let filled = format!("{body} buf.fill(0);");
        finds(&code(&filled, "make(&mut buf, len);"), 0);
        finds(&code("buf.resize(len, 0);", "make(&mut buf, len);"), 0);
    }

    #[test]
    fn finds_an_array() {
        for value in [
            "MaybeUninit::uninit().assume_init()",
            "std::mem::MaybeUninit::<[u8; 4]>::uninit().assume_init()",
            "std::mem::uninitialized()",
        ] {
            let code = format!("let mut buf: [u8; 4] = unsafe {{ {value} }};");
            finds(&reads(&format!("{code} reader.read(&mut buf)")), 1);
            finds(
                &reads(&format!("{code} buf.fill(0); reader.read(&mut buf)")),
                0,
            );
        }
        // Everything is fine in such an array.
        let code =
            "let mut buf: [MaybeUninit<u8>; 4] = unsafe { MaybeUninit::uninit().assume_init() };";
        finds(&reads(&format!("{code} reader.read(&mut buf)")), 0);
    }

    #[test]
    fn finds_who_the_caller_decides() {
        let code = |inputs: &str, call: &str| {
            format!(
                "pub fn f{inputs} {{
                    let mut buf = Vec::with_capacity(9);
                    unsafe {{ buf.set_len(9) }}
                    {call};
                }}"
            )
        };
        for (inputs, call) in [
            ("(reader: &mut dyn Read)", "reader.read(&mut buf)"),
            (
                "(mut reader: Box<dyn Read + Send>)",
                "reader.read(&mut buf)",
            ),
            (
                "(reader: Pin<&mut impl AsyncRead>)",
                "reader.poll_read(cx, &mut buf)",
            ),
            ("<F>(fill: F) where F: Fn(&mut [u8])", "fill(&mut buf)"),
            ("(mut fill: impl FnMut(&mut [u8]) -> u8)", "fill(&mut buf)"),
            ("(fill: fn(&mut [u8]))", "fill(&mut buf)"),
            ("(source: &impl Source)", "source.fill(&mut buf)"),
        ] {
            finds(&code(inputs, call), 1);
        }
        for (inputs, call) in [
            ("(reader: &mut File)", "reader.read(&mut buf)"),
            (
                "(path: impl AsRef<Path>)",
                "File::open(path).unwrap().read(&mut buf)",
            ),
            ("(map: &mut HashMap<K, V>)", "map.fill(&mut buf)"),
            ("(fill: fn(&mut [u8]))", "encode(&mut buf)"),
            (
                "(reader: impl Read)",
                "encode(&mut buf); reader.read(&mut buf)",
            ),
        ] {
            finds(&code(inputs, call), 0);
        }
        let more = "    fn more(&mut self) {
                let mut buf = Vec::with_capacity(9);
                unsafe { buf.set_len(9) }
                self.read_exact(&mut buf);
            }";
        finds(&format!("pub trait ReadMore: Read {{ {more} }}"), 1);
        finds(&format!("impl<R: Read> ReadMore for R {{ {more} }}"), 1);
        finds(&format!("impl Socket {{ {more} }}"), 0);
    }

    #[test]
    fn leaves_out_memory_that_was_written() {
        for body in [
            "let mut buf = vec![0; len]; unsafe { buf.set_len(len) };",
            "let mut buf = Vec::with_capacity(len); buf.resize(len, 0);",
            "let mut buf = Vec::with_capacity(len);
             unsafe { ptr::write_bytes(buf.as_mut_ptr(), 0, len); buf.set_len(len); }",
            "let mut buf = Vec::with_capacity(len); unsafe { buf.set_len(len); buf.fill(0); }",
            "let mut buf = Vec::with_capacity(len); unsafe { buf.set_len(0); }",
            "let mut buf = Vec::with_capacity(len); fill(buf.spare_capacity_mut());
             unsafe { buf.set_len(len); }",
            // The length of a file is something else.
            "let mut buf = NamedTempFile::new(); buf.set_len(len);",
        ] {
            finds(&reads(&format!("{body} reader.read(&mut buf)")), 0);
        }
        // Your own type does this without `unsafe`, so it has to fill the memory itself.
        let own =
            "let mut buf = Buffer::with_capacity(len); buf.set_len(len); reader.read(&mut buf)";
        let buffer = "struct Buffer(Vec<u8>); impl Buffer { fn set_len(&mut self, len: usize) { self.0.resize(len, 0); } }";
        finds(&(reads(own) + buffer), 0);
    }

    #[test]
    fn leaves_out_unsafe_functions() {
        let code = reads(
            "let mut buf = Vec::with_capacity(len);
             unsafe { buf.set_len(len) }
             reader.read(&mut buf)",
        );
        finds(&code, 1);
        finds(&code.replace("pub fn", "pub unsafe fn"), 0);
    }
}
