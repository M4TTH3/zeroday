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
