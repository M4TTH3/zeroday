//! Checks what we know about the code that the project's own macros make.

mod support;

use support::project;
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
            Kind::Function { .. } | Kind::TypeDef { .. } | Kind::FieldDef { .. }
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
        // Nobody uses this rule, or we cannot tell what it gets.
        ("($a:ident) => { fn $a() {} }", "", &["$a"]),
        (
            "($i:item $a:ident) => { fn $a() {} }",
            "m!(struct X; one);",
            &["$a"],
        ),
    ] {
        let code = format!("macro_rules! m {{ {rule} }}\n{calls}");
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
        macro_rules! mixed { ($c:expr) => { $c + 1 } }";
    let ids = "id!(Key, u8); id!(Name, String); pub struct Server; impl Server {
            set!(host: String, port: u16); get!(key -> Key); }";
    let project = project(&[
        ("src/lib.rs", "#[macro_use] mod macros; mod ids; mod web;"),
        ("src/macros.rs", macros),
        ("src/ids.rs", ids),
        (
            "src/web.rs",
            "use crate::ids::*; use crate::ids::{Key, Name, Server};
            fn f(key: Key, name: Name, server: Server, x: f64) {
                key.raw(); name.raw(); Key::new(1); key.both(); key.raw; name.raw;
                server.host(a).port(1).key(); server.key().raw(); same!(x, 0.2);
                mixed!(1_u8); mixed!(2_u16); }",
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
    ] {
        let place = first(&project, |text, kind| {
            text == code && !matches!(kind, Kind::Param { .. } | Kind::Binding { .. })
        });
        let ty = project.type_of(place).map(|ty| ty.name);
        assert_eq!(ty.as_deref(), expected, "{code}");
    }
    let both = first(&project, |text, _| text == "key.both()");
    let ty = project.type_of(both).unwrap();
    assert_eq!(
        (&*ty.name, &*ty.args[0].name),
        ("Option", "crate::ids::Key")
    );
}
