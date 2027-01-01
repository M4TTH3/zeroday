//! Checks what we know about the code that the project's own macros make.

mod support;

use support::{goes_to, project};
use zeroday_ast::{Kind, NodeId, Place, Project};

/// The first code that `is_it` accepts.
fn first(project: &Project, is_it: impl Fn(&str, &Kind) -> bool) -> Place {
    let mut all = project.files().flat_map(|(file, one)| {
        let nodes = one.tree.nodes().filter(|&node| {
            let text = one.tree.text(one.tree.node(node).span);
            is_it(text, one.tree.kind(node))
        });
        nodes.map(move |node| Place { file, node })
    });
    all.next().unwrap()
}

/// The full names of each function, type and field in the `macro_rules` of some code.
fn made(code: &str) -> Vec<String> {
    let project = project(&[("src/lib.rs", code)]);
    let (file, one) = project.files().next().unwrap();
    let is_macro = |&node: &NodeId| matches!(one.tree.kind(node), Kind::Other { name, .. } if *name == "macro_rules");
    let is_item = |&node: &NodeId| {
        matches!(
            one.tree.kind(node),
            Kind::Function { .. }
                | Kind::TypeDef { .. }
                | Kind::FieldDef { .. }
                | Kind::Variant { .. }
        )
    };
    let nodes = one.tree.nodes().filter(is_macro);
    let nodes = nodes.flat_map(|node| one.tree.inside(node)).filter(is_item);
    let names = nodes.flat_map(|node| project.full_names(Place { file, node }));
    let mut names: Vec<String> = names.map(|name| name.replace("crate::", "")).collect();
    names.sort();
    names
}

/// Each input of a macro is what the call has at that place, in the same way as for the compiler.
#[test]
fn what_a_macro_makes_has_the_names_from_each_call() {
    for (rule, calls, expected) in [
        (
            "($a:ident) => { fn $a() {} }",
            "m!(one); m!(two);",
            &["one", "two"][..],
        ),
        ("($a:ident) => { fn $a() {} }", "m!{one}", &["one"]),
        (
            "($a:ident) => { fn $a() {} }",
            "mod x { m!(one); }",
            &["x::one"],
        ),
        (
            "($a:ident, $b:ident) => { fn $b() {} }",
            "m!(one, two);",
            &["two"],
        ),
        (
            "($t:ty, $a:ident) => { fn $a() {} }",
            "m!(Vec<(u8, a::B<u8>)>, one);",
            &["one"],
        ),
        (
            "($t:ty, $a:ident) => { fn $a() {} }",
            "m!([u8; 3], one);",
            &["one"],
        ),
        (
            "($a:ident: $t:ty = $v:expr) => { fn $a() {} }",
            "m!(one: u8 = f(1, 2));",
            &["one"],
        ),
        (
            "($($a:ident),*) => { $( fn $a() {} )* }",
            "m!(one, two);",
            &["one", "two"],
        ),
        (
            "($($a:ident),* $(,)?) => { $( fn $a() {} )* }",
            "m!(one, two,);",
            &["one", "two"],
        ),
        (
            "($($a:ident,)*) => { $( fn $a() {} )* }",
            "m!(one, two,);",
            &["one", "two"],
        ),
        (
            "($($a:ident)+) => { $( fn $a() {} )+ }",
            "m!(one two);",
            &["one", "two"],
        ),
        (
            "($a:ident $(, $b:ident)*) => { fn $a() {} $( fn $b() {} )* }",
            "m!(one, two);",
            &["one", "two"],
        ),
        (
            "($(#[$at:meta])* $v:vis fn $a:ident) => { $(#[$at])* $v fn $a() {} }",
            "m!(#[inline] #[doc = \"x\"] pub(crate) fn one); m!(fn two);",
            &["one", "two"],
        ),
        (
            "($a:literal => $b:ident) => { fn $b() {} }",
            "m!(\"x\" => one); m!(-1 => two);",
            &["one", "two"],
        ),
        (
            "($b:block $a:ident) => { fn $a() { $b } }",
            "m!({ 1; 2 } one);",
            &["one"],
        ),
        (
            "($($x:tt)*) => { fn one() { $($x)* } }",
            "m!(a b (c d) => 1);",
            &["one"],
        ),
        ("(@in $a:ident) => { fn $a() {} }", "m!(@in one);", &["one"]),
        ("($v:vis) => { $v fn one() {} }", "m!();", &["one"]),
        ("($($v:vis)*) => { fn one() {} }", "m!(pub);", &["one"]),
        // Only the first rule that fits counts.
        (
            "($a:ident) => { fn $a() {} }; ($a:ident, $b:ident) => { fn $b() {} }",
            "m!(one, two); m!(three);",
            &["three", "two"],
        ),
        (
            "(first $a:ident) => { fn $a() {} }; (last $a:ident) => { struct $a; }",
            "m!(last One); m!(first two);",
            &["One", "two"],
        ),
        // Types, with their fields and methods.
        (
            "($n:ident { $($f:ident: $t:ty),* }) => { struct $n { id: u8, $($f: $t),* } }",
            "m!(One { a: u8, b: Vec<u8> }); m!(Two {});",
            &["One", "One::a", "One::b", "One::id", "Two", "Two::id"],
        ),
        (
            "($($n:ident { $($f:ident)* })*) => { $( struct $n { $($f: u8),* } )* }",
            "m!(One { a b } Two { c });",
            &["One", "One::a", "One::b", "Two", "Two::c"],
        ),
        (
            "($n:ident) => { struct $n(u8); impl $n { fn new() {} } impl Drop for $n { fn drop(&mut self) {} } }",
            "m!(One); mod x { m!(Two); }",
            &[
                "One",
                "One::0",
                "One::drop",
                "One::new",
                "x::Two",
                "x::Two::0",
                "x::Two::drop",
                "x::Two::new",
            ],
        ),
        (
            "($($n:ident),*) => { $( impl $n { fn new() {} } )* }",
            "struct One; struct Two; m!(One, Two);",
            &["One::new", "Two::new"],
        ),
        (
            "($n:ident: $($f:ident)*) => { impl $n { $( fn $f() {} )* } }",
            "struct One; m!(One: a b);",
            &["One::a", "One::b"],
        ),
        (
            "($a:ident) => { fn $a(&self) {} }",
            "struct One; impl One { m!(a); m!(b); }",
            &["One::a", "One::b"],
        ),
        (
            "($n:ident { $($c:ident $({ $($f:ident)* })?),* }) => { enum $n { $($c $({ $($f: u8),* })?),* } }",
            "m!(One { Red, Blue { a b } });",
            &[
                "One",
                "One::Blue",
                "One::Blue::a",
                "One::Blue::b",
                "One::Red",
            ],
        ),
        // An `expr` or a `ty` does not take all that is there.
        (
            "($x:expr) => {}; ($t:ident -> $a:ident) => { fn $a() {} }",
            "m!(u8 -> one);",
            &["one"],
        ),
        (
            "($x:expr) => {}; (fn $a:ident) => { fn $a() {} }",
            "m!(fn one);",
            &["one"],
        ),
        (
            "($t:ty) => {}; (@fun $a:ident) => { fn $a() {} }",
            "m!(@fun one);",
            &["one"],
        ),
        (
            "($x:expr) => {}; ($t:ty, $x:expr) => {}; ($t:ty, $b:ident $a:ident) => { fn $a() {} }",
            "m!(&'a dyn Fn(u8) -> u8, x one);",
            &["one"],
        ),
        // What is in a `$( .. )?` comes once.
        (
            "($a:ident $(, $b:ident)?) => { fn $a() {} }; ($a:ident $(, $b:ident)*) => { struct $a; }",
            "m!(one); m!(two, x); m!(Three, x, y);",
            &["Three", "one", "two"],
        ),
        // The `end` could be a `$b` too, so the compiler takes neither of the rules.
        (
            "($a:ident $($b:ident)* end) => { fn $a() {} }; ($a:ident $($b:ident)*) => { struct $a; }",
            "m!(one end);",
            &["$a", "$a"],
        ),
        // Nobody uses this rule, or we cannot tell what it gets.
        ("($a:ident) => { fn $a() {} }", "", &["$a"]),
        (
            "($p:pat, $a:ident) => { fn $a() {} }",
            "m!(X | Y, one);",
            &["$a"],
        ),
    ] {
        let code = format!("macro_rules! m {{ {rule} }}\n{calls}");
        assert_eq!(made(&code), expected, "{code}");
    }
}

/// Only a parser knows where some of these end. After each of them there is one more name.
#[test]
fn every_kind_of_input_ends_at_the_right_place() {
    for (kind, inputs) in [
        (
            "expr",
            &[
                "|c| c.root",
                "|a, b| a + b",
                "|a: HashMap<u8, u8>, (b, c)| -> HashMap<u8, u8> { a }",
                "|| 1",
                "move |a, b| a",
                "a | 1",
                "a | b || c",
                "f(1) | [2, 3][0] | 'c'",
                "f(|a, b| a, 1)",
                "x = |a, b| a",
                "if a || b { |x, y| x } else { z }",
                "return |a, b| a",
                "a < b",
                "a > b",
                "a >> 2",
                "Vec::<(u8, u8)>::new()",
                "HashMap::<u8, u8>::new()",
                "<HashMap<u8, u8> as Load>::load()",
                "1 + <u8 as Load<u8, u8>>::load()",
                "x as HashMap<u8, u8>",
                "match a { A | B => 1, _ => 2 }",
                "A { b: 1, c: |x, y| x }",
                "&'a str",
                "x?",
                "\"|\"",
            ][..],
        ),
        ("stmt", &["let x: HashMap<u8, u8> = |a, b| a", "f(1)"]),
        (
            "ty",
            &[
                "dyn Fn(u8, u8) -> u8",
                "&'a [u8]",
                "a::HashMap<Vec<u8>, B<u8>>",
            ],
        ),
        ("pat", &["Some(1)", "A { b, .. }", "0..=9", "ref mut a"]),
        ("meta", &["serde(a, b)", "doc = \"x, y\"", "a::b"]),
        ("tt", &["(a, b)", "a", "=>", "\"x\""]),
        ("lifetime", &["'a"]),
    ] {
        for input in inputs {
            let code = format!(
                "macro_rules! m {{ ($x:{kind}, $a:ident) => {{ fn $a() {{}} }}; ($($x:tt)*) => {{ fn wrong() {{}} }} }}
                m!({input}, one);"
            );
            assert_eq!(made(&code), ["one", "wrong"], "{code}");
        }
    }
    for input in [
        "fn f<T>(a: T) -> u8 where T: B { 1 }",
        "#[a(b)] pub(crate) struct A;",
        "struct A(u8);",
        "/// Text\n struct A { b: u8 }",
        "impl<T> A for B<T> { fn f() {} }",
        "const A: B = B { c: 1 };",
        "const unsafe fn f() {}",
        "use a::{b, c};",
        "type A = B<u8>;",
        "pub mod a { struct B; }",
        "enum A { B }",
    ] {
        let rules = "($x:item $a:ident) => { const A: u8 = 1; struct $a; }";
        let project = project(&[(
            "src/lib.rs",
            &format!("macro_rules! m {{ {rules} }} m!({input} One);"),
        )]);
        assert_eq!(project.defined("crate::One").len(), 1, "{input}");
    }
}

/// `/// text` is `#[doc = "text"]` for a macro.
#[test]
fn comments_that_are_docs_are_attributes() {
    let rule = "($( $(#[doc = $d:literal])+ $a:ident: $t:ty, $x:expr; )+) => { struct S { $( $(#[doc = $d])+ $a: $t ),+ } }";
    let calls =
        "m! { /// One\n one: u8, 1; // no docs\n /** Two */ /// more\n two: u8, |a, b| a; }";
    let code = format!("macro_rules! m {{ {rule} }} {calls}");
    assert_eq!(made(&code), ["S", "S::one", "S::two"]);
    let rule = "($(#[$at:meta])* struct $a:ident;) => { $(#[$at])* struct $a; }";
    let code = format!("macro_rules! m {{ {rule} }} m! {{ /// Text\n #[b] struct One; }}");
    assert_eq!(made(&code), ["One"]);
}

/// The names go through every macro in between.
#[test]
fn a_macro_can_call_others() {
    let fns = "macro_rules! m { ($a:ident) => { fn $a() {} } }";
    for (code, expected) in [
        (
            "macro_rules! n { ($b:ident) => { m!($b); } } n!(one);",
            &["one"][..],
        ),
        (
            "macro_rules! n { ($b:ident) => { mod x { } m!($b); m!(two); } } mod y { n!(one); }",
            &["y::one", "y::two"],
        ),
        (
            "macro_rules! n { ($($b:ident),*) => { $( m!($b); )* } } n!(one, two);",
            &["one", "two"],
        ),
        (
            "macro_rules! n { ($($b:ident: $($c:ident)*),*) => { $( m!($b); $( m!($c); )* )* } } n!(one: two three, four:);",
            &["four", "one", "three", "two"],
        ),
        (
            "macro_rules! n { ($($b:ident),* ; $c:ident) => { $( m!($b); )* m!($c); } } n!(; one);",
            &["one"],
        ),
        // It calls itself for the rest.
        (
            "macro_rules! n { () => {}; ($b:ident $($rest:tt)*) => { m!($b); n!($($rest)*); } } n!(one two three);",
            &["one", "three", "two"],
        ),
        (
            "macro_rules! n { ($b:ident, $($rest:tt)+) => { n!($b); n!($($rest)+); }; ($b:ident) => { m!($b); } } n!(one, two, three);",
            &["one", "three", "two"],
        ),
        (
            "macro_rules! n { (@each $b:ident) => { m!($b); }; ($($b:ident)*) => { $( n!(@each $b); )* } } n!(one two);",
            &["one", "two"],
        ),
        // What it gets is in the macro in between.
        (
            "macro_rules! n { ($b:ident) => { $crate::m!(two); impl $b { m!(new); } } } struct A; n!(A);",
            &["A::new", "two"],
        ),
        // Nobody calls it, or the call is wrong.
        ("macro_rules! n { ($b:ident) => { m!($b); } }", &["$a"]),
        (
            "macro_rules! n { ($b:ident) => { m!($b); } } n!(1);",
            &["$a"],
        ),
        (
            "macro_rules! n { ($b:ident) => { m!($b $b); } } n!(one);",
            &["$a"],
        ),
        (
            "macro_rules! n { ($($b:ident)*) => { m!($b); } } n!(one two);",
            &["$a"],
        ),
        // These never end.
        (
            "macro_rules! n { ($b:ident) => { m!($b); n!($b); } } n!(one);",
            &["one"],
        ),
        ("macro_rules! n { () => { n!(); } } n!();", &["$a"]),
        (
            "macro_rules! n { ($($b:tt)*) => { n!($($b)* $($b)*); } } n!(a);",
            &["$a"],
        ),
    ] {
        let code = format!("{fns} {code}");
        assert_eq!(made(&code), expected, "{code}");
    }
}

/// What stands before a `$a` belongs to the name too.
#[test]
fn a_call_in_a_macro_has_each_name_that_it_can_mean() {
    for (call, calls, expected) in [
        (
            "axum::routing::$a(run)",
            "m!(get); m!(post);",
            &["axum::routing::get", "axum::routing::post"][..],
        ),
        ("$crate::api::$a(run)", "m!(get);", &["crate::api::get"]),
        ("lib::$a::new(run)", "m!(One);", &["lib::One::new"]),
        ("$a(run)", "m!(get);", &["crate::get"]),
        ("$a::new(run)", "m!(One);", &["crate::One::new"]),
    ] {
        let code = format!(
            "macro_rules! m {{ ($a:ident) => {{ fn of() {{ {call}; }} }} }} {calls}
            struct One; fn get(run: u8) {{}} fn post(run: u8) {{}} mod api {{ pub fn get(run: u8) {{}} }}"
        );
        let project = project(&[("src/lib.rs", &code)]);
        let at = first(&project, |_, kind| matches!(kind, Kind::Call { .. }));
        assert_eq!(project.full_names(at), expected, "{code}");
    }
    // Each call gives both parts.
    let code =
        "macro_rules! m { ($($a:ident $b:ident),*) => { fn of() { $(std::$a::$b(run);)* } } }
        m!(fs read, net lookup); m!(env var);";
    let project = project(&[("src/lib.rs", code)]);
    let at = first(&project, |_, kind| matches!(kind, Kind::Call { .. }));
    let expected = ["std::env::var", "std::fs::read", "std::net::lookup"];
    assert_eq!(project.full_names(at), expected);
}

#[test]
fn a_macro_can_get_something_that_is_no_name() {
    let code = "macro_rules! m { ($a:expr) => { fn of() { $a(run); } } } m!(get); m!(a + b); m!(1);
        fn get(run: u8) {}";
    let project = project(&[("src/lib.rs", code)]);
    let at = first(&project, |_, kind| matches!(kind, Kind::Call { .. }));
    assert_eq!(project.full_names(at), ["crate::get"]);
}

/// So many names are too many for one function, and the scan has to say that some are missing.
#[test]
fn a_macro_with_too_many_calls_is_unclear() {
    for (count, expected) in [(500, &[][..]), (1_500, &["m"])] {
        let calls: String = (0..count).map(|number| format!("m!(f{number});")).collect();
        let code = format!("macro_rules! m {{ ($a:ident) => {{ fn $a() {{}} }} }} {calls}");
        let project = project(&[("src/lib.rs", &code)]);
        let unclear: Vec<&str> = project.unclear_macros().collect();
        assert_eq!(unclear, expected, "{count}");
    }
}

/// If it is not clear what a macro makes, a call can still go to it.
#[test]
fn a_function_with_an_unclear_name_is_not_forgotten() {
    for (rules, call) in [
        // For the compiler, `/// Text` is a `#[doc = "Text"]`.
        (
            "($a:ident) => {}; ($(#[$at:meta])* $a:ident) => { fn $a() {} }",
            "m!(\n/// Text\none);",
        ),
        // A rule can use another one, also with only a part of what it gets.
        (
            "($a:ident) => { m!($a, 1); }; ($a:ident, $x:expr) => { fn $a() {} }",
            "m!(one);",
        ),
        (
            "() => {}; ($a:ident, $($rest:tt)*) => { fn $a() {} m!($($rest)*); }",
            "m!(two, one,);",
        ),
    ] {
        let code = format!("macro_rules! m {{ {rules} }} {call} fn f() {{ one(); }}");
        assert_eq!(goes_to(&code, "one").len(), 1, "{code}");
    }
}

/// Many calls of other macros leave room for this one.
#[test]
fn a_file_can_use_macros_thousands_of_times() {
    let checks = "check!(1, 2, 3, 4);".repeat(5_000);
    let code = format!(
        "macro_rules! check {{ ($($x:expr),*) => {{}} }} macro_rules! m {{ ($a:ident) => {{ fn $a() {{}} }} }}
        {checks} m!(one);"
    );
    assert_eq!(made(&code), ["one"]);
}

/// Each of them leads to all of them again. The scan says what could be missing after that.
#[test]
fn macros_with_one_name_can_call_themselves() {
    let code = |count: usize, call: &str| {
        let clean = "macro_rules! clean { ($x:expr) => { clean!($x) } }".repeat(count);
        format!(
            "macro_rules! m {{ ($a:ident) => {{ fn $a() {{}} }} }}
            macro_rules! outer {{ ($a:ident) => {{ m!($a); }} }}
            {clean} {call} m!(one); outer!(two);"
        )
    };
    assert_eq!(made(&code(300, "")), ["one", "two"]);
    let code = code(300, "fn f(name: u8) { clean!(name); }");
    let start = std::time::Instant::now();
    assert_eq!(made(&code), ["one"]);
    let project = project(&[("src/lib.rs", &code)]);
    assert_eq!(project.unclear_macros().collect::<Vec<_>>(), ["m"]);
    let time = start.elapsed();
    assert!(time.as_secs() < 60, "{time:?}");
}

/// The macros, the types and the code can all be in different files.
#[test]
fn a_type_from_a_macro_of_another_file_is_known() {
    let macros = "macro_rules! id { ($name:ident, $inner:ty) => {
            pub struct $name { pub raw: $inner }
            impl $name { pub fn new(raw: $inner) -> Self { Self { raw } }
                pub fn raw(&self) -> $inner { self.raw } pub fn both(self) -> Option<Self> { None } } } }
        macro_rules! set { ($($name:ident: $ty:ty),*) => {
            $( pub fn $name(mut self, new: $ty) -> Self { self } )* } }
        macro_rules! get { ($name:ident -> $ty:ty) => { pub fn $name(&self) -> &$ty { todo!() } } }
        macro_rules! same { ($a:expr, $b:expr) => { $a == $b } }
        macro_rules! mixed { ($c:expr) => { $c + 1 } }
        macro_rules! wrong { ($d:expr) => { $d + 1 } }
        macro_rules! own { ($name:ident { $($field:ident: $ty:ty),* }) => { pub struct $name { $(pub $field: $ty),* } } }";
    let ids = "id!(Key, u8); id!(Name, String); pub struct Server; impl Server {
            set!(host: String, port: u16); get!(key -> Key); }
        own!(One { id: u8, size: u16 }); own!(Two { size: u32 }); include!(\"more.rs\");";
    let project = project(&[
        ("src/lib.rs", "#[macro_use] mod macros; mod ids; mod web;"),
        ("src/macros.rs", macros),
        ("src/ids.rs", ids),
        // This is the same module, and only the other file calls the macro.
        (
            "src/more.rs",
            "fn g(more: Key) { more.raw(); Key::new(2); }",
        ),
        (
            "src/web.rs",
            "use crate::ids::*; use crate::ids::{Key, Name, One, Server, Two};
            fn f(key: Key, name: Name, server: Server, x: f64, one: One, two: Two) {
                key.raw(); name.raw(); Key::new(1); key.both(); key.raw; name.raw;
                server.host(a).port(1).key(); server.key().raw(); same!(x, 0.2);
                mixed!(1_u8); mixed!(2_u16); wrong!(1_u8); wrong!(1, 2);
                one.id; one.size; two.size; }",
        ),
    ]);
    for (code, expected) in [
        ("key.raw()", Some("u8")),
        ("name.raw()", Some("String")),
        ("key.raw", Some("u8")),
        ("name.raw", Some("String")),
        ("Key::new(1)", Some("crate::ids::Key")),
        ("server.host(a)", Some("crate::ids::Server")),
        ("server.host(a).port(1)", Some("crate::ids::Server")),
        ("server.host(a).port(1).key()", Some("crate::ids::Key")),
        ("server.key().raw()", Some("u8")),
        ("$a", Some("f64")),
        ("$c", None),
        // Nobody knows what the other call is about.
        ("$d", None),
        // The type is the one from the same turn, and from the call for the same type.
        ("one.id", Some("u8")),
        ("one.size", Some("u16")),
        ("two.size", Some("u32")),
        ("more.raw()", Some("u8")),
    ] {
        let place = first(&project, |text, kind| {
            text == code && !matches!(kind, Kind::Param { .. } | Kind::Binding { .. })
        });
        let ty = project.type_of(place).map(|ty| ty.name);
        assert_eq!(ty.as_deref(), expected, "{code}");
    }
    let here = first(&project, |text, _| text == "Key::new(2)");
    assert_eq!(project.full_names(here), ["crate::ids::Key::new"]);
    let both = first(&project, |text, _| text == "key.both()");
    let ty = project.type_of(both).unwrap();
    assert_eq!(
        (&*ty.name, &*ty.args[0].name),
        ("Option", "crate::ids::Key")
    );
}
