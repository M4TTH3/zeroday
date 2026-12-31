//! Checks whether two pieces of code are the same value, and which value a field gets.

mod support;

use support::messages;
use zeroday::sdk::{Code, FileCx, Findings};

/// What `is_same_value` says about the inputs of `it(a, b)`.
fn is_same(items: &str, a: &str, b: &str) -> String {
    let code = format!(
        "use std::time::Duration;
         const MINUTE: u64 = 60;
         const WAIT: Duration = Duration::from_secs(MINUTE);
         #[cfg(unix)] const SIZE: u8 = 1; #[cfg(windows)] const SIZE: u8 = 2;
         static mut COUNT: u8 = 1;
         enum State {{ Open, Shut(u8) }}
         struct Pair {{ x: u8, y: u8 }}
         {items}
         const NOT: u32 = !0; const NOT_LONG: u64 = !0; const NO: bool = !true;
         impl From<u8> for Pair {{ fn from(x: u8) -> Self {{ Pair {{ x, y: 0 }} }} }}
         fn f(x: X, mut m: M, r: &mut u8) {{
             let one = 1; let count = COUNT; let held = *x.borrow();
             let tmp = make(); let target = &tmp; let moved = tmp; let again = target.clone();
             let other = make(); let text = tmp.to_string();
             let mut free = make(); let late = &free; let mut loose = &tmp; loose = &other;
             let Some(part) = tmp else {{ return }}; let (left, right) = tmp;
             let made = Pair {{ x: tmp, y: 1 }};
             #[cfg(unix)] let each = 1; #[cfg(windows)] let each = 2;
             it({a}, {b}); it({b}, {a});
         }}"
    );
    let rule = |cx: FileCx, out: &mut Findings| {
        for it in cx.calls("it") {
            let args = it.args();
            out.report(it, format!("{:?}", args[0].is_same_value(args[1])));
        }
    };
    let found = messages(&[("src/lib.rs", &code)], rule);
    assert_eq!(found[0], found[1], "{a} and {b}");
    found[0].clone()
}

#[test]
fn some_code_can_be_the_same_value() {
    let (yes, no, unknown) = ("Some(true)", "Some(false)", "None");
    for (a, b, expected) in [
        ("1", "1", yes),
        ("1", "2", no),
        ("60", "MINUTE", yes),
        ("4 * 1024", "4096_usize", yes),
        ("-1", "-1", yes),
        ("-1", "-2", no),
        ("0.5", "0.50", yes),
        ("0.5", "0.6f32", no),
        ("true", "true", yes),
        ("true", "false", no),
        ("'a'", "'b'", no),
        ("'a'", "'\\u{61}'", yes),
        ("'\\0'", "'\\x00'", yes),
        ("'\\''", "'\"'", no),
        ("'\\n'", "'n'", no),
        ("b'/'", "47", yes),
        ("b'/'", "b'\\x2f'", yes),
        ("b'/'", "'/'", unknown),
        ("b'/'", "48", no),
        ("!true", "!true", yes),
        ("!true", "!false", no),
        ("!x", "!x", yes),
        ("NO", "!true", yes),
        ("\"1\".to_string()", "\"1\"", yes),
        ("\"a\"", "\"a\".to_owned()", yes),
        ("\"a\"", "concat!(\"a\", \"b\")", no),
        ("\"a\"", "1", no),
        ("one", "1", yes),
        // It does not matter what is in a variable, if both names have the same.
        ("tmp", "tmp", yes),
        ("target", "tmp", yes),
        ("&target", "tmp.clone()", yes),
        ("moved", "target", yes),
        ("again", "moved", yes),
        ("made", "Pair { y: 1, x: target }", yes),
        ("made", "Pair { y: 2, x: target }", no),
        ("target", "other", unknown),
        ("tmp", "make()", unknown),
        ("late", "free", unknown),
        ("loose", "tmp", unknown),
        ("part", "tmp", unknown),
        ("part", "part", yes),
        ("left", "tmp", unknown),
        ("left", "right", unknown),
        ("text", "tmp", unknown),
        ("text", "text", yes),
        ("&one", "one.clone()", yes),
        // Durations, also with another unit.
        ("Duration::from_secs(60)", "WAIT", yes),
        (
            "Duration::from_secs(60)",
            "Duration::from_secs(MINUTE)",
            yes,
        ),
        (
            "Duration::from_millis(60_000)",
            "std::time::Duration::from_secs(60)",
            yes,
        ),
        ("Duration::from_secs(61)", "WAIT", no),
        ("Duration::from_secs(n())", "WAIT", unknown),
        // What is made of parts.
        ("Some(1)", "Some(one)", yes),
        ("Some(1)", "Some(2)", no),
        ("Some(1)", "None", no),
        ("None", "None", yes),
        ("Some(1)", "Ok(1)", unknown),
        ("(1, 2)", "(1, 2)", yes),
        ("(1, 2)", "(1, 3)", no),
        ("[1, 2]", "[1]", no),
        ("[0; 8]", "[0; 9]", no),
        ("State::Open", "crate::State::Open", yes),
        ("State::Open", "State::Shut(1)", no),
        ("State::Shut(1)", "State::Shut(2)", no),
        ("State::Shut(1)", "State::Shut(n())", unknown),
        ("Pair { x: 1, y: 2 }", "Pair { y: 2, x: 1 }", yes),
        ("Pair { x: 1, y: 2 }", "Pair { x: 1, y: 3 }", no),
        ("Pair { x: 1, ..p() }", "Pair { x: 1, ..p() }", unknown),
        // Nobody can know.
        ("SIZE", "1", unknown),
        ("SIZE", "SIZE", yes),
        ("COUNT", "1", unknown),
        ("COUNT", "COUNT", unknown),
        ("count", "COUNT", unknown),
        ("held", "*x.borrow()", unknown),
        ("r", "r", unknown),
        ("*r", "*r", unknown),
        ("each", "each", unknown),
        ("each", "1", unknown),
        ("NOT", "NOT_LONG", unknown),
        ("!0", "!0", unknown),
        ("!0", "!1", unknown),
        ("1.to_string()", "\"1\"", unknown),
        ("n()", "n()", unknown),
        ("n(1)", "n(1)", unknown),
        ("Instant::now()", "Instant::now()", unknown),
        ("String::new()", "String::new()", yes),
        ("x", "x", yes),
        ("m", "m", unknown),
        ("x", "1", unknown),
        ("x.a", "x.a", unknown),
        ("lib::A", "lib::A", yes),
        ("lib::A", "lib::B", unknown),
        ("u8::MAX", "255", yes),
    ] {
        assert_eq!(is_same("", a, b), expected, "{a} and {b}");
    }
    // In a constant, a call always gives the same.
    let items = "const A: Id = Id::of(1); const B: Id = Id::of(1); const C: Id = Id::of(2);
        static D: Id = Id::of(1); static E: Id = Id::of(1);
        trait T { const F: u8 = 1; }";
    assert_eq!(is_same(items, "A", "B"), yes);
    assert_eq!(is_same(items, "A", "Id::of(1)"), yes);
    assert_eq!(is_same(items, "A", "C"), unknown);
    assert_eq!(is_same(items, "D", "E"), unknown);
    assert_eq!(is_same(items, "T::F", "1"), unknown);
}

/// Only the types say that these are not the same.
#[test]
fn types_can_make_another_value() {
    let (yes, unknown) = ("Some(true)", "None");
    let of_types = [
        ("Head", "Head", yes),
        ("Head", "Foot", unknown),
        ("Head", "crate::Head", yes),
        ("Head", "Hat", yes),
        ("Head", "other::Head", unknown),
        ("u32", "u32", yes),
        ("u32", "u64", unknown),
        ("&Head", "Head", unknown),
        ("&Head", "&Head", yes),
        ("&Head", "&mut Head", unknown),
        ("[Head; 4]", "[Head; 4]", yes),
        ("[Head; 4]", "[Head; 5]", unknown),
        ("[Head; FOUR]", "[Head; FOUR]", yes),
        ("[Head; FOUR]", "[Head; other::FOUR]", unknown),
        ("Vec<Option<Head>>", "Vec<Option<crate::Head>>", yes),
        ("Vec<Option<Head>>", "Vec<Option<Foot>>", unknown),
        ("(Head, u8)", "(Foot, u8)", unknown),
        ("dyn Shape", "dyn other::Shape", unknown),
        ("fn(Head) -> u8", "fn(Head) -> u8", yes),
        ("fn(Head) -> u8", "fn(Foot) -> u8", unknown),
        ("*const Head", "*mut Head", unknown),
        ("lib::Row", "lib::Row", yes),
        ("lib::Row", "lib::Line", unknown),
        ("<Head as Shape>::Out", "<Foot as Shape>::Out", unknown),
    ];
    let items = "use std::mem::{self, size_of}; use crate::Head as Hat;
        struct Head(u8); struct Foot(u32); const FOUR: usize = 4;
        trait Shape { type Out; const SIDES: usize; const TWICE: usize = 2; }
        mod other { pub struct Head(u64); pub const FOUR: usize = lib::four(); pub trait Shape {} }
        struct Table<T>(T); type Heads = Table<Head>; type Feet = Table<Foot>;
        impl<T: Shape> Table<T> {
            const SIZE: usize = size_of::<T>(); const OWN: usize = size_of::<Self>();
            const SIDES: usize = T::SIDES; const LIMIT: usize = 5;
        }
        struct List<T>(T); impl<T: Shape> List<T> {
            const SIZE: usize = size_of::<T>(); const SIDES: usize = T::SIDES;
        }
        impl Head { const OWN: usize = size_of::<Self>(); const BITS: usize = <Self as lib::Bits>::BITS; }
        impl Foot { const OWN: usize = size_of::<Self>(); const BITS: usize = <Self as lib::Bits>::BITS; }
        impl Shape for Head { type Out = u8; const SIDES: usize = 1; }
        impl Shape for Foot { type Out = u16; const SIDES: usize = 2; }
        const fn pack<T>() -> usize { size_of::<T>() }
        const fn plain(x: usize) -> usize { x + 1 }
        type LibHeads = lib::Table<Head>; type LibFeet = lib::Table<Foot>;
        const BYTE: u8 = 1; const LONG: u32 = 1;
        macro_rules! sizes { ($a:ty, $b:ty) => {
            const MADE: usize = size_of::<$a>(); const MADE_TOO: usize = size_of::<$b>();
        } }";
    let is_same = |values: &str, a: &str, b: &str| is_same(&format!("{items} {values}"), a, b);
    for (a, b, expected) in of_types {
        let values = |a: &str, b: &str| format!("const A: usize = {a}; const B: usize = {b};");
        for (start, end) in [
            ("size_of::<", ">()"),
            ("pack::<", ">()"),
            ("lib::Table::<", ">::SIZE"),
            ("lib::Table::<", ">::size(1)"),
            ("lib::ROWS.count::<", ">()"),
            ("2 * align_of::<", ">()"),
        ] {
            let [a, b] = [a, b].map(|ty| format!("{start}{ty}{end}"));
            assert_eq!(is_same(&values(&a, &b), "A", "B"), expected, "{a} and {b}");
        }
        let [a, b] = [a, b].map(|ty| format!("lib::POINTER as {ty}"));
        assert_eq!(is_same(&values(&a, &b), "A", "B"), expected, "{a} and {b}");
    }
    for (a, b, expected) in [
        ("mem::size_of::<Head>()", "std::mem::size_of::<Head>()", yes),
        // Here nobody sees the types.
        ("Heads::SIZE", "Feet::SIZE", unknown),
        ("Heads::SIZE", "Heads::SIZE", yes),
        ("Heads::LIMIT", "Feet::LIMIT", yes),
        ("Table::<Head>::SIZE", "Table::<Foot>::SIZE", unknown),
        ("Table::<Head>::SIZE", "Table::<Head>::SIZE", yes),
        ("Table::<Head>::SIZE", "List::<Head>::SIZE", unknown),
        ("Table::<Head>::SIDES", "List::<Foot>::SIDES", unknown),
        ("Table::<Head>::OWN", "Table::<Foot>::OWN", unknown),
        ("Head::OWN", "Foot::OWN", unknown),
        ("Head::OWN", "Head::OWN", yes),
        ("Head::BITS", "Foot::BITS", unknown),
        ("<Head as Shape>::SIDES", "<Foot as Shape>::SIDES", unknown),
        ("<Head as Shape>::TWICE", "<Head as Shape>::TWICE", yes),
        ("LibHeads::size()", "LibFeet::size()", unknown),
        ("LibHeads::SIZE", "LibFeet::SIZE", unknown),
        ("MADE", "MADE_TOO", unknown),
        // The value has a type too.
        ("size_of_val(&BYTE)", "size_of_val(&LONG)", unknown),
        ("size_of_val(&1_u8)", "size_of_val(&1_u32)", unknown),
        ("size_of_val(&BYTE)", "size_of_val(&BYTE)", yes),
        ("BYTE.leading_zeros()", "LONG.leading_zeros()", unknown),
        ("BYTE.leading_zeros()", "1_u8.leading_zeros()", yes),
        ("1_u8.leading_zeros()", "1.leading_zeros()", unknown),
        ("plain(1)", "plain(FOUR - 3)", yes),
    ] {
        let values = format!("const A: usize = {a}; const B: usize = {b};");
        assert_eq!(is_same(&values, "A", "B"), expected, "{a} and {b}");
    }
    // Only the constant says which one it is.
    for (ty, other, value, expected) in [
        (
            "lib::Table<Head>",
            "lib::Table<Foot>",
            "lib::Table::new()",
            unknown,
        ),
        (
            "lib::Table<Head>",
            "lib::Table<Head>",
            "lib::Table::new()",
            yes,
        ),
        (
            "&lib::Table<Head>",
            "lib::Table<Head>",
            "lib::Table::new()",
            yes,
        ),
        ("Head", "Foot", "lib::zeroed()", unknown),
        ("Table<u8>", "Table<u16>", "Table(lib::zeroed())", unknown),
        ("[u8; 2]", "[u16; 2]", "[lib::zeroed(), 1]", unknown),
        ("u8", "u16", "1", yes),
        ("Option<u8>", "Option<u16>", "None", yes),
    ] {
        let values = format!("const A: {ty} = {value}; const B: {other} = {value};");
        assert_eq!(
            is_same(&values, "A", "B"),
            expected,
            "{value} for {ty} and {other}"
        );
    }
}

#[test]
fn chains_and_signs_are_values_too() {
    let (yes, no, unknown) = ("Some(true)", "Some(false)", "None");
    for (a, b, expected) in [
        ("1", "-1", no),
        ("-1", "-MINUTE", no),
        ("-60", "-MINUTE", yes),
        ("0", "-0", yes),
        ("0.5", "-0.5", no),
        ("-0.5", "-0.50", yes),
        ("0.0", "-0.0", unknown),
        ("1", "-x", unknown),
        ("-x", "-x", yes),
        ("b\"ab\"", "b\"ab\"", yes),
        ("b\"ab\"", "b\"a\\x62\"", yes),
        ("b\"ab\"", "b\"ac\"", no),
        ("b\"a\\n\"", "br\"a\\n\"", no),
        ("br#\"ab\"#", "b\"ab\"", yes),
        ("b\"ab\"", "\"ab\"", unknown),
        (
            "Duration::from_secs(5).as_millis()",
            "Duration::from_millis(5000).as_millis()",
            yes,
        ),
        ("Duration::from_secs(5).as_millis()", "5_000", yes),
        ("Duration::from_secs(5).as_millis()", "WAIT.as_millis()", no),
        ("Duration::from_millis(1_900).as_secs()", "1", yes),
        (
            "WAIT.as_secs_f64()",
            "Duration::from_secs(60).as_secs_f64()",
            yes,
        ),
        ("WAIT.as_secs_f64()", "WAIT.as_secs_f32()", unknown),
        ("WAIT.as_secs_f64()", "WAIT.mul_f64(2.0)", unknown),
        ("lib::wait().as_millis()", "5_000", unknown),
        // Outside of a constant, a method can give something else each time.
        ("lib::SET.add(1)", "lib::SET.add(1)", unknown),
        ("x.next()", "x.next()", unknown),
    ] {
        assert_eq!(is_same("", a, b), expected, "{a} and {b}");
    }
    for (a, b, expected) in [
        ("lib::SET.add(b' ')", "lib::SET.add(b' ')", yes),
        ("lib::SET.add(b' ')", "lib::SET.add(32)", yes),
        (
            "lib::SET.add(b' ').add(b'/')",
            "lib::SET.add(b' ').add(b'/')",
            yes,
        ),
        (
            "lib::SET.add(b' ').add(b'/')",
            "lib::SET.add(b' ').add(b'?')",
            unknown,
        ),
        (
            "lib::SET.add(b' ')",
            "lib::SET.add(b' ').add(b' ')",
            unknown,
        ),
        ("lib::SET.add(b' ')", "lib::SET.remove(b' ')", unknown),
        ("lib::SET.add(b' ')", "lib::ALL.add(b' ')", unknown),
    ] {
        let items =
            format!("const A: lib::Set = {a}; const B: lib::Set = {b}; static C: lib::Set = {a};");
        assert_eq!(is_same(&items, "A", "B"), expected, "{a} and {b}");
        assert_eq!(is_same(&items, "C", "C"), unknown, "{a}");
    }
}

/// Two of these can be made alike, and one of them can change before the other.
#[test]
fn a_static_can_have_something_that_changes() {
    let (yes, unknown) = ("Some(true)", "None");
    let values = [
        ("AtomicU8", "AtomicU8::new(0)"),
        ("Mutex<u8>", "Mutex::new(0)"),
        ("LazyLock<Set>", "LazyLock::new(lib::set)"),
        ("[AtomicU8; 1]", "[AtomicU8::new(0)]"),
        ("Hits", "Hits { all: AtomicU8::new(0) }"),
        ("Option<AtomicU8>", "Some(AtomicU8::new(0))"),
        ("lib::Set", "lib::NONE.add(1)"),
        ("lib::Set", "lib::ONE | lib::TWO"),
    ];
    let starts = [
        "static",
        "pub static",
        "pub(crate) static",
        "pub(super) static",
        "pub(self) static",
        "pub(in crate::inner) static",
        "pub /* static */ (crate) /* const */ static",
        "#[used] pub(crate) static",
        "/// A const.\n pub(crate) static",
    ];
    let items = "struct Hits { all: AtomicU8 }";
    for (ty, value) in values {
        for start in starts {
            let of = |start: &str| {
                format!("{items} {start} A: {ty} = {value}; {start} B: {ty} = {value};")
            };
            let code = of(start);
            assert_eq!(is_same(&code, "A", "B"), unknown, "{code}");
            // A constant is made again each time, so nothing can change it.
            let code = of(&start.replace("static", "const"));
            assert_eq!(is_same(&code, "A", "B"), yes, "{code}");
        }
        let code = format!(
            "{items} macro_rules! make {{ ($name:ident) => {{
                pub(crate) static $name: {ty} = {value};
            }} }}
            make!(A); make!(B);"
        );
        assert_eq!(is_same(&code, "A", "B"), unknown, "{code}");
    }
    // Nothing can change in these.
    let items = "pub(crate) static A: [u8; 2] = [1, 2]; pub(crate) static B: [u8; 2] = [1, 2];";
    assert_eq!(is_same(items, "A", "B"), yes);
}

/// The signs are the same, but not what comes out.
#[test]
fn a_sum_depends_on_the_types() {
    let (yes, no, unknown) = ("Some(true)", "Some(false)", "None");
    for (ty, value, other_ty, other, expected) in [
        ("u8", "7 / 2", "f32", "7.0 / 2.0", unknown),
        ("u8", "7 / 2", "u32", "7 / 2", yes),
        ("u8", "7 / 2", "u32", "3", yes),
        ("u8", "7 / 2", "u32", "4", no),
        ("bool", "7 / 2 > X", "bool", "7.0 / 2.0 > X", unknown),
        ("bool", "7. / 2. > X", "bool", "7.0 / 2.0 > X", yes),
        ("f32", "1.0 / 3.0", "f64", "1.0 / 3.0", unknown),
        ("f64", "1.0 / 3.0", "f64", "1.0 / 3.0", yes),
        ("f32", "F / 3.0", "f64", "D / 3.0", unknown),
        ("bool", "F / 3.0 > 0.3", "bool", "D / 3.0 > 0.3", unknown),
        ("bool", "F / 3.0 > 0.3", "bool", "F / 3.0 > 0.3", yes),
        (
            "[f32; 1]",
            "[1.0 / 3.0]",
            "[f64; 1]",
            "[1.0 / 3.0]",
            unknown,
        ),
        // In an `i32`, this is below zero.
        ("i32", "1 << 31", "u32", "1 << 31", unknown),
        ("i32", "1 << 31", "u32", "2147483648", unknown),
        ("i32", "1 << 31", "i32", "1 << 31", yes),
        ("i32", "1 << 31", "i32", "-2147483648", unknown),
        ("u32", "1 << 31", "u64", "1 << 31", yes),
        ("u32", "1 << 31", "u64", "2147483648", yes),
        ("i32", "1 << 30", "u32", "1 << 30", yes),
        ("i32", "1 << 30", "u32", "1 << 29", no),
        ("i32", "-(1 << 30)", "i64", "-(1 << 30)", yes),
        ("i8", "1 << 7", "u8", "1 << 7", unknown),
        ("Flags", "1 << 31", "u32", "1 << 31", unknown),
        ("u8", "255 << 1", "u8", "254", unknown),
        ("u8", "255 << 1", "u16", "255 << 1", unknown),
        ("i64", "SIGN as i64", "i64", "TOP as i64", unknown),
        ("i64", "SIGN as i64", "i64", "2147483648", unknown),
        (
            "i64",
            "(1_i32 << 31) as i64",
            "i64",
            "(1_u32 << 31) as i64",
            unknown,
        ),
        ("[i32; 1]", "[1 << 31]", "[u32; 1]", "[1 << 31]", unknown),
        ("[i32; 1]", "[1 << 3]", "[u32; 1]", "[1 << 3]", yes),
        (
            "Option<i32>",
            "Some(1 << 31)",
            "Option<u32>",
            "Some(1 << 31)",
            unknown,
        ),
        (
            "Option<i32>",
            "Some(1 << 31)",
            "Option<i32>",
            "Some(1 << 31)",
            yes,
        ),
        (
            "Option<i32>",
            "Some(1 << 31)",
            "Option<i32>",
            "Some(1 << 30)",
            no,
        ),
        (
            "Option<i32>",
            "Some(-(1 << 30))",
            "Option<i64>",
            "Some(-(1 << 30))",
            unknown,
        ),
        ("[u16; 1]", "[300]", "[u32; 1]", "[300]", yes),
        // One of the two has lost a bit more on the way.
        ("f64", "0.1_f32 as f64", "f64", "0.1_f64 as f64", unknown),
        ("f64", "0.1_f32 as f64", "f64", "0.1 as f64", unknown),
        ("f64", "0.1_f32 as f64", "f64", "0.1_f32 as f64", yes),
        ("f64", "-0.1_f32 as f64", "f64", "-0.1_f64 as f64", unknown),
        ("f64", "F as f64", "f64", "D as f64", unknown),
        ("f64", "F as f64", "f64", "F as f64", yes),
        ("f64", "lib::of(F)", "f64", "lib::of(D)", unknown),
        ("f64", "lib::of(7)", "f64", "lib::of(7.0)", unknown),
        (
            "f64",
            "lib::of((7, 1))",
            "f64",
            "lib::of((7.0, 1))",
            unknown,
        ),
        ("f64", "lib::of([1_u8])", "f64", "lib::of([1_u16])", unknown),
        ("f64", "lib::of([1_u8])", "f64", "lib::of([1_u8])", yes),
        (
            "u64",
            "300_u16 as u8 as u64",
            "u64",
            "300_u32 as u8 as u64",
            unknown,
        ),
        // For a plain number they make no difference.
        ("f32", "0.1", "f64", "0.1", yes),
        ("u8", "1", "u16", "1", yes),
        ("u32", "lib::X + 1", "u32", "lib::X + 1", yes),
        ("u32", "lib::X + 1", "u32", "lib::X + 2", unknown),
    ] {
        let items = format!(
            "type Flags = i32; const F: f32 = 0.1; const D: f64 = 0.1;
             const SIGN: i32 = 1 << 31; const TOP: u32 = 1 << 31;
             const A: {ty} = {value}; pub(crate) const B: {other_ty} = {other};"
        );
        let text = format!("{value} for {ty}, and {other} for {other_ty}");
        assert_eq!(is_same(&items, "A", "B"), expected, "{text}");
    }
    // Nobody knows the type of the second one.
    let items = "const SIGN: i32 = 1 << 31;";
    assert_eq!(is_same(items, "SIGN", "1 << 31"), unknown);
    // The same without a constant.
    for (a, b, expected) in [
        ("1 << 20", "1_048_576", yes),
        ("1_i32 << 31", "1_u32 << 31", unknown),
        ("1_i32 << 30", "1_u32 << 30", yes),
        ("0.1_f32 as f64", "0.1_f64 as f64", unknown),
    ] {
        assert_eq!(is_same("", a, b), expected, "{a} and {b}");
    }
}

/// `T` and `Self` are not the same type everywhere.
#[test]
fn a_type_belongs_to_the_code_around_it() {
    let code = "trait Shape { const SIDES: usize; } struct Table<T>(T); struct Other<T>(T);
        impl<T> Table<T> { const SIZE: usize = size_of::<T>(); }
        fn first<T>() { it(Table::<T>::SIZE); it(Table::<T>::SIZE); }
        fn second<T>() { it(Table::<T>::SIZE); }
        impl<T> Other<T> { fn third() { it(Table::<T>::SIZE); } }
        impl Table<u8> { fn bytes() { it(Self::SIZE); it(Self::SIZE); } }
        impl Table<u64> { fn longs() { it(Self::SIZE); } }
        fn sides<T: Shape>() { it(T::SIDES); it(T::SIDES); }
        fn more_sides<T: Shape>() { it(T::SIDES); }";
    let rule = |cx: FileCx, out: &mut Findings| {
        let all = cx.calls("it");
        for (at, one) in all.iter().enumerate() {
            for (other_at, other) in all.iter().enumerate().skip(at + 1) {
                let is_same = one.args()[0].is_same_value(other.args()[0]);
                assert_eq!(is_same, other.args()[0].is_same_value(one.args()[0]));
                if is_same.is_some() {
                    out.report(*one, format!("{at} and {other_at}: {is_same:?}"));
                }
            }
        }
    };
    let found = messages(&[("src/lib.rs", code)], rule);
    let expected = ["0 and 1", "4 and 5", "7 and 8"].map(|pair| format!("{pair}: Some(true)"));
    assert_eq!(found, expected);
}

/// Written by somebody who wants us to be slow.
#[test]
fn large_types_are_no_problem() {
    let ty = format!("({})", "Vec<Option<u8>>, ".repeat(5_000));
    let deep = format!("{}u8{}", "Vec<".repeat(40), ">".repeat(40));
    let sum = format!("size_of::<{deep}>(), ").repeat(400);
    for value in [format!("size_of::<{ty}>()"), format!("[{sum}]")] {
        let items = format!("const A: usize = {value}; const B: usize = {value};");
        is_same(&items, "A", "B");
    }
}

/// What `field_values("delay")` has for the input of `it(..)`.
fn delays(items: &str, given: &str) -> String {
    let code = format!(
        "pub struct Limits {{ delay: u64, size: u8 }}
         {items}
         fn f(x: u64, y: u64) {{ it({given}); }}"
    );
    let rule = |cx: FileCx, out: &mut Findings| {
        let limits = cx.calls("it")[0].args()[0];
        let values = limits.field_values("delay").into_iter();
        out.report(
            limits,
            values.map(Code::text).collect::<Vec<_>>().join(", "),
        );
    };
    messages(&[("src/lib.rs", &code)], rule).concat()
}

#[test]
fn a_field_gets_a_value() {
    for (new, given, expected) in [
        (
            "fn new(a: u64) -> Self { Self { delay: a, size: 1 } }",
            "Limits::new(x)",
            "x",
        ),
        (
            "fn new(size: u8, delay: u64) -> Self { Self { delay, size } }",
            "Limits::new(1, x)",
            "x",
        ),
        (
            "fn new(a: u64) -> Self { Limits { size: 1, delay: a.into() } }",
            "Limits::new(x + 1)",
            "x + 1",
        ),
        (
            "fn new() -> Self { Self { delay: 60, size: 1 } }",
            "Limits::new()",
            "60",
        ),
        (
            "fn new(a: u64) -> Self { Self { delay: a * 2, size: 1 } }",
            "Limits::new(x)",
            "a * 2",
        ),
        (
            "fn new(a: u64) -> Self { let b = a; Self { delay: b, size: 1 } }",
            "Limits::new(x)",
            "x",
        ),
        (
            "fn new(a: u64) -> Self { let new = Self { delay: a, size: 1 }; new }",
            "Limits::new(x)",
            "x",
        ),
        // Through one more function.
        (
            "fn new(a: u64) -> Self { Self::with(1, a) } fn with(size: u8, b: u64) -> Self { Self { delay: b, size } }",
            "Limits::new(x)",
            "x",
        ),
        (
            "fn new() -> Self { Self::with(7) } fn with(b: u64) -> Self { Self { delay: b, size: 1 } }",
            "Limits::new()",
            "7",
        ),
        // With errors, boxes and branches.
        (
            "fn new(a: u64) -> Result<Self, E> { if a > 9 { return Err(E); } Ok(Self { delay: a, size: 1 }) }",
            "Limits::new(x)?",
            "x",
        ),
        (
            "fn new(a: u64) -> Arc<Self> { Arc::new(Self { delay: a, size: 1 }) }",
            "Limits::new(x)",
            "x",
        ),
        (
            "fn new(a: u64) -> Self { if a > 9 { return Self { delay: 9, size: 1 }; } Self { delay: a, size: 1 } }",
            "Limits::new(x)",
            "9, x",
        ),
        (
            "fn new(a: u64) -> Self { match a { 0 => Self { delay: 1, size: 1 }, _ => Self { delay: a, size: 1 } } }",
            "Limits::new(x)",
            "1, x",
        ),
        (
            "fn new(a: u64) -> Result<Self, E> { check(a)?; Ok(Self { delay: a, size: 1 }) }",
            "Limits::new(x)?",
            "x",
        ),
        (
            "fn new(a: u64) -> Result<Self, E> { if a > 9 { Err(E) } else { Ok(Self { delay: a, size: 1 }) } }",
            "Limits::new(x)?",
            "x",
        ),
        // One for each system.
        (
            "fn new(a: u64) -> Self { Self { #[cfg(unix)] delay: a, #[cfg(not(unix))] delay: 0, size: 1 } }",
            "Limits::new(x)",
            "x, 0",
        ),
        (
            "fn new() -> Self { #[cfg(unix)] { Self { delay: 1, size: 1 } } #[cfg(not(unix))] { Self { delay: 2, size: 1 } } }",
            "Limits::new()",
            "1, 2",
        ),
        (
            "fn new(a: u64) -> Result<Self, E> { #[cfg(unix)] { if a > 9 { Err(E) } else { Ok(Self { delay: a, size: 1 }) } } #[cfg(not(unix))] { Err(E) } }",
            "Limits::new(x)?",
            "x",
        ),
        (
            "fn new() -> Self { let new = { #[cfg(unix)] { Self { delay: 1, size: 1 } } #[cfg(windows)] { Self { delay: 2, size: 1 } } }; new }",
            "Limits::new()",
            "1, 2",
        ),
        (
            "fn new() -> Self { #[cfg(unix)] { setup(); } #[cfg(unix)] { Self { delay: 1, size: 1 } } #[cfg(windows)] { Self { delay: 2, size: 1 } } }",
            "Limits::new()",
            "1, 2",
        ),
        (
            "fn new(a: Self) -> Self { Self { #[cfg(unix)] delay: 3, ..a } }",
            "Limits::new(Limits { delay: x, size: 1 })",
            "3, x",
        ),
        // A base, and a method on one.
        (
            "fn new(a: u64) -> Self { Self { delay: a, size: 1 } } fn small(a: u64) -> Self { Self { size: 0, ..Self::new(a) } }",
            "Limits::small(x)",
            "x",
        ),
        (
            "fn wait(self, a: u64) -> Self { Self { delay: a, ..self } }",
            "Limits { delay: 1, size: 1 }.wait(x)",
            "x",
        ),
        (
            "fn sized(self, size: u8) -> Self { Self { size, ..self } }",
            "Limits { delay: x, size: 1 }.sized(2)",
            "x",
        ),
        // Nobody knows.
        (
            "fn wait(&mut self, a: u64) -> &mut Self { self.delay = a; self }",
            "Limits { delay: 1, size: 1 }.wait(x)",
            "",
        ),
        (
            "fn wait(mut self, a: u64) -> Self { self.delay = a; self }",
            "Limits { delay: 1, size: 1 }.wait(x)",
            "",
        ),
        (
            "fn fix(l: &mut Limits, a: u64) -> &mut Limits { l.delay = a; l }",
            "Limits::fix(&mut Limits { delay: 1, size: 1 }, x)",
            "",
        ),
        (
            "fn new(a: u64) -> Self { let new = &mut Self { delay: 1, size: 1 }; new.delay = a; *new }",
            "Limits::new(x)",
            "",
        ),
        (
            "fn new(a: &mut u64) -> Self { *a = 5; Self { delay: *a, size: 1 } }",
            "Limits::new(&mut x)",
            "*a",
        ),
        (
            "fn new() -> Self { #[cfg(unix)] { Self { delay: 1, size: 1 } } #[cfg(windows)] { lib::make() } }",
            "Limits::new()",
            "",
        ),
        (
            "fn new(a: u64) -> Self { Self { size: 1, ..Default::default() } }",
            "Limits::new(x)",
            "",
        ),
        (
            "fn new(a: u64) -> Self { let mut new = Self { delay: a, size: 1 }; new.delay = 3; new }",
            "Limits::new(x)",
            "",
        ),
        (
            "fn new(a: u64) -> Self { lib::make(a) }",
            "Limits::new(x)",
            "",
        ),
        (
            "fn new(a: u64) -> Self { if a > 9 { return lib::make(a); } Self { delay: a, size: 1 } }",
            "Limits::new(x)",
            "",
        ),
        (
            "fn new(a: u64) -> Self { Self::new(a) }",
            "Limits::new(x)",
            "",
        ),
        (
            "fn wait(self, a: u64) -> Self { Self { delay: a, ..self } }",
            "make().wait(x)",
            "",
        ),
        ("", "lib::make(x)", ""),
        ("", "x", ""),
    ] {
        assert_eq!(
            delays(&format!("impl Limits {{ {new} }}"), given),
            expected,
            "{new} {given}"
        );
    }
    assert_eq!(delays("", "Limits { delay: x, size: 1 }"), "x");
    assert_eq!(
        delays("", "&Limits { size: 1, ..Limits { delay: y, size: 2 } }"),
        "y"
    );
    let trait_code =
        "impl Default for Limits { fn default() -> Self { Self { delay: 5, size: 1 } } }";
    assert_eq!(delays(trait_code, "Limits::default()"), "5");
    assert_eq!(
        delays(trait_code, "Limits { size: 2, ..Limits::default() }"),
        "5"
    );
}
