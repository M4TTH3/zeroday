//! Checks which functions of the project a call can go to.

use zeroday_ast::{Certainty, Kind, NodeId, Package, Place, Project};

fn project(files: &[(&str, &str)]) -> Project {
    let read =
        |(path, code): &(&str, &str)| ((*path).to_owned(), zeroday_rust::read((*code).to_owned()));
    Project::new(files.iter().map(read).collect(), Vec::new())
}

/// The last call in the function `f` that has this name.
fn last_call(project: &Project, name: &str) -> Place {
    let mut found = None;
    for (id, file) in project.files() {
        let tree = &file.tree;
        let text = |node: NodeId| tree.kind(node).name().map(|name| tree.text(name));
        let is_f = |&node: &NodeId| {
            matches!(tree.kind(node), Kind::Function { .. }) && text(node) == Some("f")
        };
        for node in tree.nodes().filter(is_f).flat_map(|node| tree.inside(node)) {
            let is_call = matches!(tree.kind(node), Kind::MethodCall { .. } | Kind::Call { .. });
            if is_call && text(tree.name_node(node)) == Some(name) {
                found = Some(Place { file: id, node });
            }
        }
    }
    found.unwrap_or_else(|| panic!("no call of {name}"))
}

/// Where a call goes, such as `sure A::go` or `maybe B::go`. Checks that the way back says the
/// same.
fn targets(files: &[(&str, &str)], name: &str) -> Vec<String> {
    let project = project(files);
    let call = last_call(&project, name);
    let calls = project.calls();
    let targets = calls.targets_of_call(&project, call);
    let how = match targets.certainty {
        Certainty::Sure => "sure",
        Certainty::OneOfFew => "one of",
        Certainty::SameName => "maybe",
    };
    let shown = |&function: &Place| {
        let callers = calls.callers(function).iter();
        let mut callers = callers.filter(|caller| caller.call == call);
        assert_eq!(callers.next().unwrap().certainty, targets.certainty);
        let line = {
            let tree = &project.file(function.file).tree;
            tree.line(tree.node(function.node).span.start)
        };
        let names = project.full_names(function).join(" or ");
        format!("{how} {} {line}", names.replace("crate::", ""))
    };
    let mut all: Vec<String> = targets.functions.iter().map(shown).collect();
    all.sort();
    all
}

/// The same for one file, without the lines.
fn goes_to(code: &str, name: &str) -> Vec<String> {
    let all = targets(&[("src/lib.rs", code)], name).into_iter();
    all.map(|one| one.rsplit_once(' ').unwrap().0.to_owned())
        .collect()
}

fn check(code: &str, name: &str, expected: &[&str]) {
    assert_eq!(goes_to(code, name), expected, "{code}");
}

/// The `get` of a map comes before the one of a trait, so no such call goes to the project.
#[test]
fn a_method_of_the_standard_library_comes_before_one_of_a_trait() {
    let own = "use std::collections::HashMap; use std::path::{Path, PathBuf};
        use tokio::sync::oneshot::Sender; use reqwest::Client;
        trait Storage { fn get(&self, key: &str); fn save(&self, key: &str); }
        impl<T: AsRef<Path>> Storage for T {
            fn get(&self, key: &str) {} fn save(&self, key: &str) {} }
        struct Mail; impl Mail { fn send(&self, x: u8) {} fn save(&self, key: &str) {} }";
    let added = &["maybe <T>::get"][..];
    let saved = &["maybe <T>::save"][..];
    for (code, name, expected) in [
        (
            "fn f(map: HashMap<String, u8>) { map.get(x); }",
            "get",
            &[][..],
        ),
        ("fn f(map: &mut Vec<u8>) { map.get(0); }", "get", &[]),
        (
            "fn f(map: Arc<HashMap<String, u8>>) { map.get(x); }",
            "get",
            &[],
        ),
        ("fn f(tx: Sender<u8>) { tx.send(1); }", "send", &[]),
        (
            "fn f(tx: Option<Sender<u8>>) { if let Some(tx) = tx { tx.send(1); } }",
            "send",
            &[],
        ),
        // These have no such method, so it has to be the one of the trait.
        ("fn f(path: PathBuf) { path.get(x); }", "get", added),
        ("fn f(path: PathBuf) { path.save(x); }", "save", saved),
        ("fn f(path: Client) { path.save(x); }", "save", saved),
        // Nobody knows what it is.
        ("fn f() { let map = make(); map.get(x); }", "get", added),
        (
            "fn f() { let mail = make(); mail.save(x); }",
            "save",
            &["maybe <T>::save", "maybe Mail::save"],
        ),
        (
            "fn f(mail: Unknown) { mail.send(1); }",
            "send",
            &["maybe Mail::send"],
        ),
    ] {
        check(&format!("{own} {code}"), name, expected);
    }
}

/// Otherwise every `len` of a type with a `Deref` is a call of each `len` in the project.
#[test]
fn a_deref_says_whose_method_it_is() {
    let own = "use std::ops::Deref;
        struct Other; impl Other { fn len(&self) {} fn go(&self) {} }
        struct Inner; impl Inner { fn go(&self) {} fn run(&self) {} }
        struct Page; impl Page { fn go(&self) {} }
        trait Tell { fn tell(&self); } impl<T> Tell for T { fn tell(&self) {} }";
    let to = |target: &str| {
        format!(
            "{own} struct Bits(X); impl Deref for Bits {{ type Target = {target};
            fn deref(&self) -> &{target} {{ &self.0 }} }}"
        )
    };
    let both = &["maybe Inner::go", "maybe Other::go", "maybe Page::go"][..];
    for (code, name, expected) in [
        (format!("{} fn f(b: Bits) {{ b.len(); }}", to("[bool]")), "len", &[][..]),
        (format!("{} fn f(b: Bits) {{ b.len(); }}", to("str")), "len", &[]),
        (format!("{} fn f(b: &Arc<Bits>) {{ b.len(); }}", to("Vec<u8>")), "len", &[]),
        (format!("{} fn f(b: Bits) {{ b.go(); }}", to("Inner")), "go", &["sure Inner::go"]),
        (format!("{} fn f(b: Bits) {{ b.go(); }}", to("Arc<Inner>")), "go", &["sure Inner::go"]),
        (format!("{} fn f(b: Bits) {{ b.tell(); }}", to("[bool]")), "tell", &["maybe <T>::tell"]),
        // Nobody knows what `Unknown` is.
        (format!("{} fn f(b: Bits) {{ b.go(); }}", to("Unknown")), "go", both),
        // The type has no such method, and leads nowhere.
        (format!("{own} fn f(b: Page) {{ b.len(); }}"), "len", &[]),
        (format!("{own} fn f(b: Page) {{ b.tell(); }}"), "tell", &["maybe <T>::tell"]),
        // An own one hides what it leads to.
        (
            format!("{} impl Bits {{ fn go(&self) {{}} }} fn f(b: Bits) {{ b.go(); }}", to("Inner")),
            "go",
            &["sure Bits::go"],
        ),
        // For a type with a parameter, it is what is in the brackets.
        (
            format!("{own} struct Held<A, B>(A, B); impl<X, Y> Deref for Held<Y, X> {{ type Target = X; }}
                fn f(b: Held<Page, Inner>) {{ b.go(); }}"),
            "go",
            &["sure Inner::go"],
        ),
        (
            format!("{own} #[derive(Deref)] struct Held(Inner); fn f(b: Held) {{ b.go(); }}"),
            "go",
            &["sure Inner::go"],
        ),
        // It leads back to itself.
        (
            format!("{own} struct A; struct B; impl Deref for A {{ type Target = B; }}
                impl Deref for B {{ type Target = A; }} fn f(a: A) {{ a.go(); }}"),
            "go",
            both,
        ),
        // There is one for each system.
        (
            format!("{own} struct A; #[cfg(unix)] impl Deref for A {{ type Target = Inner; }}
                #[cfg(windows)] impl Deref for A {{ type Target = Page; }} fn f(a: A) {{ a.go(); }}"),
            "go",
            both,
        ),
        // A macro can write one.
        (
            format!("{own} struct A; lead!(A, Inner); fn f(a: A) {{ a.go(); }}"),
            "go",
            both,
        ),
    ] {
        check(&code, name, expected);
    }
}

#[test]
fn the_own_method_of_a_type_comes_before_one_of_a_trait() {
    let own = "trait Go { fn go(&self); fn eat(self); } struct A; struct B;
        impl Go for A { fn go(&self) {} fn eat(self) {} } impl Go for B { fn go(&self) {} }";
    // The lines say which one it is.
    let code = |of_type: &str, f: &str| format!("{own}\nimpl A {{ {of_type} }}\n{f}");
    for (of_type, f, name, expected) in [
        (
            "fn go(&self) {}",
            "fn f(a: A) { a.go(); }",
            "go",
            &["sure A::go 3"][..],
        ),
        (
            "fn go(&self) {}",
            "fn f(a: A) { A::go(&a); }",
            "go",
            &["sure A::go 3"],
        ),
        (
            "fn go(&self) {}",
            "fn f(a: A) { <A as Go>::go(&a); }",
            "go",
            &["sure A::go 2"],
        ),
        (
            "fn go(&self) {}",
            "fn f(a: &dyn Go) { a.go(); }",
            "go",
            &["one of A::go 2", "one of B::go 2"],
        ),
        // A `self` comes before a `&self`.
        (
            "fn eat(&self) {}",
            "fn f(a: A) { a.eat(); }",
            "eat",
            &["one of A::eat 2", "one of A::eat 3"],
        ),
        // On other systems it is the one of the trait.
        (
            "#[cfg(unix)] fn go(&self) {}",
            "fn f(a: A) { a.go(); }",
            "go",
            &["one of A::go 2", "one of A::go 3"],
        ),
    ] {
        let code = code(of_type, f);
        assert_eq!(targets(&[("src/lib.rs", &code)], name), expected, "{code}");
    }
}

/// A `Store` can also read, so a call on one is not lost.
#[test]
fn a_trait_has_the_methods_of_the_traits_it_needs() {
    let own = "use std::sync::Arc;
        trait Base { fn close(&self) {} }
        trait Read: Base + Send { fn find(&self); }
        trait Store: Read { fn save(&self); }
        trait Late where Self: Read {}
        struct Db; impl Base for Db {} impl Read for Db { fn find(&self) {} }
        impl Store for Db { fn save(&self) {} } impl Late for Db {}
        struct Other; impl Other { fn find(&self) {} }";
    let find = &["one of Db::find"][..];
    for (code, name, expected) in [
        ("fn f<S: Store>(s: S) { s.find(); }", "find", find),
        ("fn f<S: Store>(s: &S) { s.find(); }", "find", find),
        ("fn f<S: Store>(s: Arc<S>) { s.find(); }", "find", find),
        (
            "fn f<S>(s: Box<S>) where S: Store { s.find(); }",
            "find",
            find,
        ),
        ("fn f(s: Arc<dyn Store>) { s.find(); }", "find", find),
        ("fn f(s: &dyn Store) { s.find(); }", "find", find),
        ("fn f(s: impl Store) { s.find(); }", "find", find),
        ("fn f(s: Arc<dyn Late>) { s.find(); }", "find", find),
        ("fn f<S: Late>(s: Arc<S>) { s.find(); }", "find", find),
        (
            "fn f<S: Store>(s: Arc<S>) { s.close(); }",
            "close",
            &["one of Base::close"],
        ),
        (
            "fn f<S: Store>(s: Arc<S>) { s.save(); }",
            "save",
            &["one of Db::save"],
        ),
        (
            "struct App<S> { s: Arc<S> } impl<S: Store> App<S> { fn f(&self) { self.s.find(); } }",
            "find",
            find,
        ),
        // The code asks for nothing that has a `find`.
        (
            "fn f<S>(s: Arc<S>) { s.find(); }",
            "find",
            &["maybe Db::find", "maybe Other::find"],
        ),
    ] {
        check(&format!("{own} {code}"), name, expected);
    }
    // Two that need each other are no Rust, but nothing gets stuck.
    let odd =
        "trait A: B {} trait B: A { fn go(&self); } struct X; impl B for X { fn go(&self) {} }
        fn f(x: &dyn A) { x.go(); }";
    check(odd, "go", &["one of X::go"]);
}

#[test]
fn a_trait_for_other_types_needs_an_import() {
    let own = "pub trait Users { fn find_user(&self); }
        impl Users for sqlx::Pool<sqlx::Postgres> { fn find_user(&self) {} }
        impl<T: AsRef<str>> crate::more::More for T { fn more(&self) {} }";
    let more = "pub trait More { fn more(&self); }";
    let start = "mod users; mod more; mod page;";
    for (page, name, expected) in [
        (
            "use crate::users::Users; fn f(db: sqlx::PgPool) { db.find_user(); }",
            "find_user",
            &["maybe sqlx::Pool::find_user 2"][..],
        ),
        (
            "fn f(db: sqlx::PgPool) { db.find_user(); }",
            "find_user",
            &[],
        ),
        (
            "use crate::more::More as _; fn f(a: http::Uri) { a.more(); }",
            "more",
            &["maybe <T>::more 3"],
        ),
        (
            "use crate::more::*; fn f(a: http::Uri) { a.more(); }",
            "more",
            &["maybe <T>::more 3"],
        ),
        (
            "use super::*; fn f(a: http::Uri) { a.more(); }",
            "more",
            &["maybe <T>::more 3"],
        ),
        (
            "mod a { use std::fmt::*; } fn f(a: http::Uri) { a.more(); }",
            "more",
            &[],
        ),
        ("fn f(a: http::Uri) { a.more(); }", "more", &[]),
        // The parent of `tests` is this file.
        (
            "fn f(a: http::Uri) { a.more(); } mod tests { use super::*; }",
            "more",
            &[],
        ),
    ] {
        let files = [
            ("src/lib.rs", start),
            ("src/users.rs", own),
            ("src/more.rs", more),
            ("src/page.rs", page),
        ];
        assert_eq!(targets(&files, name), expected, "{page}");
    }
}

#[test]
fn a_call_outside_of_a_function_has_targets_too() {
    let code = "static A: u8 = load(); fn load() -> u8 { 1 }";
    let project = project(&[("src/lib.rs", code)]);
    let (file, found) = project.files().next().unwrap();
    let is_call = |&id: &NodeId| matches!(found.tree.kind(id), Kind::Call { .. });
    let node = found.tree.nodes().find(is_call).unwrap();
    let targets = project
        .calls()
        .targets_of_call(&project, Place { file, node });
    assert_eq!(
        (targets.functions.len(), targets.certainty),
        (1, Certainty::Sure)
    );
}

/// Each file has a method with the same name, and calls one that nobody knows.
#[test]
fn thousands_of_files_with_one_method_name_are_no_problem() {
    let count = 2_000;
    let one = |n| {
        let code = format!(
            "use other::Db; use crate::Save; struct S{n}; impl Save for S{n} {{ fn save(&self) {{}} }}
            fn f(db: &Db) {{ db.save(); }}"
        );
        (format!("src/m{n}.rs"), zeroday_rust::read(code))
    };
    let modules: String = (0..count).map(|n| format!("mod m{n}; ")).collect();
    let root = format!("{modules} trait Save {{ fn save(&self); }}");
    let mut files: Vec<_> = (0..count).map(one).collect();
    files.push(("src/lib.rs".to_owned(), zeroday_rust::read(root)));
    let project = Project::new(files, Vec::new());
    // The trait is not for `Db`.
    let call = last_call(&project, "save");
    let targets = project.calls().targets_of_call(&project, call);
    assert_eq!(targets.functions, []);
}

/// `impl Ext for Vec<u8>` is not for every `Vec`.
#[test]
fn a_trait_for_a_list_of_something_is_not_for_all_lists() {
    let code = |ty: &str| {
        format!(
            "struct Db; trait Ext {{ fn first(&self) -> u8; }}
            impl Ext for Vec<u8> {{ fn first(&self) -> u8 {{ 1 }} }}
            fn f<T>(all: {ty}) {{ all.first(); }}"
        )
    };
    let ours: &[&str] = &["sure Vec::first"];
    let unsure: &[&str] = &["one of Vec::first"];
    for (ty, expected) in [
        ("Vec<u8>", ours),
        ("&Vec<u8>", ours),
        ("std::sync::Arc<Vec<u8>>", ours),
        ("Vec<Db>", &[]),
        ("Vec<String>", &[]),
        ("Vec<Vec<u8>>", &[]),
        // These can be another name for `u8`.
        ("Vec<_>", unsure),
        ("Vec<lib::Byte>", unsure),
    ] {
        check(&code(ty), "first", expected);
    }
    // This one is for all of them.
    for ty in ["Vec<u8>", "Vec<Db>", "Vec<_>"] {
        let code = code(ty).replace("impl Ext for Vec<u8>", "impl<T> Ext for Vec<T>");
        check(&code, "first", ours);
    }
    // A `Box<Db>` can turn into the other one.
    let code = "trait Store {} struct Db; trait Ext { fn go(&self); }
        impl Ext for Vec<Box<dyn Store>> { fn go(&self) {} } fn f(all: Vec<Box<Db>>) { all.go(); }";
    check(code, "go", &["one of Vec::go"]);
}

/// If nobody knows the type, the number of inputs still says something.
#[test]
fn a_method_with_another_number_of_inputs_is_no_target() {
    let code = |call: &str| {
        format!(
            "struct A; impl A {{ fn go(&self) {{}} }} struct B; impl B {{ fn go(&self, n: u8) {{}} }}
            fn f() {{ let x = make(); {call}; }}"
        )
    };
    check(&code("x.go()"), "go", &["maybe A::go"]);
    check(&code("x.go(1)"), "go", &["maybe B::go"]);
    check(&code("x.go(1, 2)"), "go", &[]);
}

/// The type in the brackets can have several names, and then it can still be this one.
#[test]
fn a_type_with_two_versions_can_be_each_of_them() {
    let two = "#[cfg(test)] type Clock = Fake; #[cfg(not(test))] type Clock = Real;";
    let imported = "mod a { pub use super::Fake as Clock; pub use super::Real; }
        #[cfg(test)] use a::Clock; #[cfg(not(test))] use a::Real as Clock;";
    for (clock, ty, expected) in [
        (two, "Vec<Clock>", "one of Vec::go"),
        (imported, "Vec<Clock>", "one of Vec::go"),
        ("type Clock = Real;", "Vec<Clock>", "sure Vec::go"),
        // The project has only one, so it has to be this.
        (two, "Svc<Clock>", "sure Svc::go"),
        (two, "Svc<_>", "sure Svc::go"),
    ] {
        let name = ty.split('<').next().unwrap();
        let code = format!(
            "struct Real; struct Fake; {clock} struct Svc<C>(C); trait Go {{ fn go(&self); }}
            impl Go for {name}<Real> {{ fn go(&self) {{}} }} fn f(w: {ty}) {{ w.go(); }}"
        );
        check(&code, "go", &[expected]);
    }
    let code = "struct Real; struct Fake; type Clock = Fake; trait Go { fn go(&self); }
        impl Go for Vec<Real> { fn go(&self) {} } fn f(w: Vec<Clock>) { w.go(); }";
    // Only the name fits.
    check(code, "go", &["maybe Vec::go"]);
}

/// For `let b = Builder { s: Ready }`, nobody says what the `S` is.
#[test]
fn the_only_method_of_an_own_type_is_sure() {
    let own = "struct Draft; struct Ready; struct B<S> { s: S } struct Other;
        impl B<Ready> { fn build(self) {} } fn f() { let b = B { s: Ready }; b.build(); }";
    let both = &["one of B::build", "one of B::build"][..];
    for (more, expected) in [
        ("", &["sure B::build"][..]),
        ("impl Other { fn build(self) {} }", &["sure B::build"]),
        ("impl B<Draft> { fn build(self) {} }", both),
        // These can have the one for a `B<Draft>`.
        (
            "trait Make { fn build(&self) {} } impl Make for B<Draft> {}",
            &["one of B::build"],
        ),
        (
            "impl std::ops::Deref for B<Draft> { type Target = Other; } impl Other { fn build(&self) {} }",
            &["one of B::build"],
        ),
        (
            "macro_rules! make { () => { impl B<Draft> { fn build(self) {} } } } make!();",
            both,
        ),
    ] {
        check(&format!("{own} {more}"), "build", expected);
    }
}

/// Nobody can say what `StatusCode::OK` is, but it is none of our types.
#[test]
fn a_value_of_a_library_has_no_methods_of_our_types() {
    let own = "use axum::{http::{header, StatusCode}, response::IntoResponse}; use other::{Client, Shared};
        use db::Pool;
        struct Fault; impl IntoResponse for Fault { fn into_response(self) {} }
        struct Mine; impl Mine { fn save(&self) {} fn load() -> Mine { Mine } const EMPTY: Mine = Mine; }
        trait Close { fn close(&self) {} } impl Close for Mine {}
        trait Tell { fn tell(&self); } impl<T> Tell for T { fn tell(&self) {} }
        trait Log { fn log(&self); fn note(&self) {} } impl Log for StatusCode { fn log(&self) {} }
        type Db = Pool<u8>; trait Users { fn find(&self) {} } impl Users for Db {}";
    let answer = &["maybe Fault::into_response"][..];
    let save = &["maybe Mine::save"][..];
    for (code, name, expected) in [
        (
            "fn f() { StatusCode::OK.into_response(); }",
            "into_response",
            &[][..],
        ),
        (
            "fn f() { axum::http::StatusCode::OK.into_response(); }",
            "into_response",
            &[],
        ),
        (
            "fn f() { let code = StatusCode::OK; code.into_response(); }",
            "into_response",
            &[],
        ),
        (
            "fn f(a: bool) { let code = if a { StatusCode::OK } else { StatusCode::GONE };
            code.into_response(); }",
            "into_response",
            &[],
        ),
        (
            "fn f() { header::ACCEPT.into_response(); }",
            "into_response",
            &[],
        ),
        ("fn f() { (&StatusCode::OK).save(); }", "save", &[]),
        ("fn f() { Client::new().save(); }", "save", &[]),
        ("fn f() { Client::local().save(); }", "save", &[]),
        (
            "fn f(to: &str) { Client::open(to, 1_u8).save(); }",
            "save",
            &[],
        ),
        ("fn f(to: &str) { Client::open(to)?.save(); }", "save", &[]),
        (
            "fn f(to: &str) { Client::open(to).unwrap().save(); }",
            "save",
            &[],
        ),
        ("fn f() { Client::local().close(); }", "close", &[]),
        // Those that the project gives to types of others.
        (
            "fn f() { StatusCode::OK.tell(); }",
            "tell",
            &["maybe <T>::tell"],
        ),
        (
            "fn f() { Client::local().tell(); }",
            "tell",
            &["maybe <T>::tell"],
        ),
        (
            "fn f() { StatusCode::OK.log(); }",
            "log",
            &["maybe axum::http::StatusCode::log"],
        ),
        (
            "fn f() { StatusCode::OK.note(); }",
            "note",
            &["maybe Log::note"],
        ),
        (
            "fn f() { Pool::local().find(); }",
            "find",
            &["maybe Users::find"],
        ),
        // These can give one of our types.
        ("fn f(a: &str) { other::from_str(a).save(); }", "save", save),
        (
            "fn f(a: &str) { other::from_str(a)?.save(); }",
            "save",
            save,
        ),
        // A trait can have these too, and then they give what the code around needs.
        (
            "fn f(b: &[u8]) { let x = Client::decode(b).unwrap(); x.save(); }",
            "save",
            save,
        ),
        ("fn f() { Client::parse().save(); }", "save", save),
        (
            "fn f(b: &[u8]) { Client::try_from_slice(b)?.save(); }",
            "save",
            save,
        ),
        // But these make the type itself.
        ("fn f() { Client::with_limit(5_u8).save(); }", "save", &[]),
        ("fn f() { Client::Named(5_u8).save(); }", "save", &[]),
        ("fn f() { Shared::with(Mine).save(); }", "save", save),
        ("fn f() { Shared::with(make()).save(); }", "save", save),
        ("fn f() { Shared::with(|| Mine).save(); }", "save", save),
        ("fn f() { Shared::<Mine>::local().save(); }", "save", save),
        ("fn f() { Shared::local::<Mine>().save(); }", "save", save),
        ("fn f() { Shared::<Mine>::EMPTY.save(); }", "save", save),
        ("fn f() { Client::local().get().save(); }", "save", save),
        // Nobody says where these are from.
        ("use other::*; fn f() { Thing::OK.save(); }", "save", save),
        (
            "fn f() { Thing::OK.into_response(); }",
            "into_response",
            answer,
        ),
        ("fn f<T: Load>() { T::EMPTY.save(); }", "save", save),
        // And these are ours.
        (
            "fn f() { Mine::load().save(); }",
            "save",
            &["sure Mine::save"],
        ),
        (
            "fn f() { Mine::EMPTY.save(); }",
            "save",
            &["sure Mine::save"],
        ),
    ] {
        check(&format!("{own} {code}"), name, expected);
    }
    // Another package of the project is no library, also if we do not see where it has this from.
    let library = "pub struct Page; impl Page { pub fn save(&self) {} } make_pages!();";
    let app = "use shop::Page; fn f() { Page::START.save(); }";
    for (package, count) in [("shop", 1), ("other", 0)] {
        let files = [("shop/src/lib.rs", library), ("app/src/lib.rs", app)];
        let read =
            |(path, code): (&str, &str)| (path.to_owned(), zeroday_rust::read(code.to_owned()));
        let packages = [("shop", package), ("app", "app")].map(|(folder, name)| Package {
            folder: folder.to_owned(),
            name: name.to_owned(),
            published_as: name.to_owned(),
            dependencies: ["shop".to_owned()].into(),
            ..Package::default()
        });
        let project = Project::new(files.map(read).into(), packages.into());
        let call = last_call(&project, "save");
        let targets = project.calls().targets_of_call(&project, call);
        assert_eq!(targets.functions.len(), count, "{package}");
    }
}

/// The `finish` of `f.debug_struct(..)` is not one of yours.
#[test]
fn what_formats_never_goes_to_the_project() {
    let code = |body: &str| {
        format!(
            "use std::fmt; struct Writer; impl Writer {{ fn finish(self) {{}} fn field(&self) {{}} }}
            impl fmt::Debug for Writer {{ fn f(&self, f: &mut fmt::Formatter) -> fmt::Result {{ {body} }} }}"
        )
    };
    for body in [
        "let mut f = f.debug_struct(\"Writer\"); f.field(\"a\", 1); f.finish()",
        "f.debug_struct(\"Writer\").field(\"a\", 1).finish()",
        "f.debug_list().entries(self.all).finish()",
    ] {
        check(&code(body), "finish", &[]);
    }
    check(&code("self.finish()"), "finish", &["sure Writer::finish"]);
    check(
        &code("make().finish()"),
        "finish",
        &["maybe Writer::finish"],
    );
}

/// A `*const T` has methods of its own, and none of the `T`.
#[test]
fn a_pointer_never_goes_to_the_project() {
    let code = |body: &str| {
        format!(
            "struct Db; impl Db {{ fn add(&self, n: usize) {{}} }}
            fn f(db: &Db, at: *const Db) {{ {body} }}"
        )
    };
    check(&code("at.add(1)"), "add", &[]);
    check(&code("(db as *const Db).add(1)"), "add", &[]);
    check(&code("(*at).add(1)"), "add", &["sure Db::add"]);
    check(&code("db.add(1)"), "add", &["sure Db::add"]);
}

/// `0.5` is an `f64` or an `f32`, and code that comes later can say which one.
#[test]
fn a_number_with_a_dot_can_be_an_f32() {
    let own = "trait Half { fn half(self); } impl Half for f32 { fn half(self) {} }
        impl Half for f64 { fn half(self) {} } fn g(x: f32) {}";
    let both = &["maybe f32::half", "maybe f64::half"][..];
    for (code, expected) in [
        (
            "fn f(xs: Vec<f32>) { let mut y = 0.0; for x in xs { y += x; } y.half(); }",
            both,
        ),
        ("fn f() { let x = 0.5; g(x); x.half(); }", both),
        ("fn f() { let x = 0.5; x.sqrt().half(); }", both),
        (
            "fn f() { let x: f64 = 0.5; x.half(); }",
            &["sure f64::half"],
        ),
        (
            "fn f() { let x: f32 = 0.5; x.half(); }",
            &["sure f32::half"],
        ),
        ("fn f() { let x = 0.5_f32; x.half(); }", &["sure f32::half"]),
        (
            "fn f(a: f64) { let x = 0.5; (x * a).half(); }",
            &["sure f64::half"],
        ),
        (
            "fn f(a: f32) { let x = 0.5; (x * a).half(); }",
            &["sure f32::half"],
        ),
        (
            "fn f(a: f32) { let x = 0.5; (a * x).half(); }",
            &["sure f32::half"],
        ),
        ("fn f(a: f64) { a.sqrt().half(); }", &["sure f64::half"]),
    ] {
        check(&format!("{own} {code}"), "half", expected);
    }
}

/// What the tests below start with. Each type has a `size`, but only some are `Small`.
const SIZES: &str = "use std::sync::Arc;
    trait Num { fn size(&self) {} fn make() {} } trait Small: Num { fn tell(&self) { } }
    struct Big; struct One; struct Two;
    impl Num for Big { fn size(&self) {} fn make() {} }
    impl Num for One { fn size(&self) {} fn make() {} } impl Small for One {}
    impl Num for i32 { fn size(&self) {} fn make() {} } impl Small for i32 {}";

/// With `S: Small`, the `size` of a type that is no `Small` cannot be meant.
#[test]
fn a_type_parameter_is_only_a_type_with_all_its_traits() {
    let small = &["one of Num::size", "one of One::size", "one of i32::size"][..];
    let all = &[
        "one of Big::size",
        "one of Num::size",
        "one of One::size",
        "one of i32::size",
    ][..];
    for (code, expected) in [
        ("fn f<S: Num>(at: S) { at.size(); }", all),
        ("fn f<S: Small>(at: S) { at.size(); }", small),
        ("fn f<S: Num + Small>(at: S) { at.size(); }", small),
        ("fn f<S: Num>(at: S) where S: Small { at.size(); }", small),
        (
            "fn f<S>(at: &Arc<S>) where S: Copy + Small { at.size(); }",
            small,
        ),
        ("fn f<S: Small>(all: &[S]) { all[0].size(); }", small),
        (
            "fn f<S: Small>(at: S) { let g = || at.size(); g(); }",
            small,
        ),
        ("async fn f<S: Small>(at: S) { at.size(); }", small),
        // These are types that can be any `Small` too.
        ("fn f(at: &dyn Small) { at.size(); }", small),
        ("fn f(at: Box<dyn Small + Send>) { at.size(); }", small),
        ("fn f(at: Box<dyn Send + Small>) { at.size(); }", small),
        ("fn f(at: impl Small) { at.size(); }", small),
        ("fn f(at: &(impl Num + Small)) { at.size(); }", small),
        ("fn f(at: impl Send + Num) { at.size(); }", all),
        (
            "fn make() -> impl Small { One } fn f() { make().size(); }",
            small,
        ),
        ("trait Show: Small { fn f(&self) { self.size(); } }", small),
        (
            "impl<S: Small> Drop for Page<S> { fn f(&self) { self.0.size(); } } struct Page<S>(S);",
            small,
        ),
        (
            "struct Page<S>(S); impl<S: Num> Page<S> { fn f(&self) where S: Small { self.0.size(); } }",
            small,
        ),
        // Without an instance.
        ("fn f<S: Small>(at: S) { S::size(&at); }", small),
        ("fn f<S: Small>(at: S) { <S as Num>::size(&at); }", small),
        (
            "trait Show: Small { fn f(&self) { Self::size(self); } }",
            small,
        ),
    ] {
        check(&format!("{SIZES} {code}"), "size", expected);
    }
}

/// The type in `H::At` has the traits that the trait of `H` says.
#[test]
fn a_type_in_a_trait_has_its_own_traits() {
    let own = format!(
        "{SIZES} trait Holder {{ type At: Small; type Any; fn at(&self) -> Self::At; }}
        trait More: Holder {{}} struct Both<H: Holder> {{ at: H::At }}
        struct Real; impl Holder for Real {{ type At = One; type Any = u8; }}"
    );
    let small = &["one of Num::size", "one of One::size", "one of i32::size"][..];
    let any = &[
        "maybe Big::size",
        "maybe Num::size",
        "maybe One::size",
        "maybe i32::size",
    ][..];
    for (code, expected) in [
        ("fn f<H: Holder>(at: H::At) { at.size(); }", small),
        ("fn f<H: More>(at: H::At) { at.size(); }", small),
        (
            "fn f<H: Holder>(at: <H as Holder>::At) { at.size(); }",
            small,
        ),
        ("fn f<H: Holder>(all: &[H::At]) { all[0].size(); }", small),
        (
            "fn f<H: Holder>(at: H::Any) where H::Any: Small { at.size(); }",
            small,
        ),
        (
            "fn f<H: Holder>(at: H::Any) where <H as Holder>::Any: Small { at.size(); }",
            small,
        ),
        ("fn f<H: Holder>(of: H) { of.at().size(); }", small),
        ("fn f<K: Holder>(of: Both<K>) { of.at.size(); }", small),
        (
            "trait Show: Holder { fn f(&self, at: Self::At) { at.size(); } }",
            small,
        ),
        ("fn f<H: Holder>(at: H::At) { H::At::size(&at); }", small),
        (
            "fn f(of: Both<Real>) { of.at.size(); }",
            &["sure One::size"],
        ),
        // Nobody says anything about this one.
        ("fn f<H: Holder>(at: H::Any) { at.size(); }", any),
        // The `H` over there is not the one here.
        (
            "fn make<H>() -> H::Any { x } fn f<H: Holder>() where H::Any: Small { make().size(); }",
            any,
        ),
    ] {
        check(&format!("{own} {code}"), "size", expected);
    }
}

/// An `impl<T: Num> Small for T` gives the trait to others.
#[test]
fn a_trait_can_come_from_another_one() {
    let own = "trait Num { fn size(&self); } trait Small: Num {} trait Tiny {}
        struct Big; struct One; struct Two;
        impl Num for Big { fn size(&self) {} } impl Num for One { fn size(&self) {} }
        impl Num for Two { fn size(&self) {} } impl Num for [u8] { fn size(&self) {} }";
    let f = "fn f<S: Small>(at: S) { at.size(); }";
    let all = &[
        "one of <[ u8 ]>::size",
        "one of Big::size",
        "one of One::size",
        "one of Two::size",
    ][..];
    let tiny = &["one of One::size"][..];
    let both = &["one of One::size", "one of Two::size"][..];
    for (code, expected) in [
        ("impl<T: Num> Small for T {}", all),
        ("impl<T: Tiny> Small for T {} impl Tiny for One {}", tiny),
        (
            "impl<T: Num + Tiny> Small for T {} impl Tiny for One {}",
            tiny,
        ),
        (
            "impl<T: Num> Small for T where T: Tiny {} impl Tiny for One {}",
            tiny,
        ),
        (
            "impl<T: Tiny> Small for T {} impl Tiny for One {} impl Small for Two {}",
            both,
        ),
        (
            "impl Small for One {} impl Small for Two where Big: Copy {}",
            both,
        ),
        ("impl<T: Small> Small for &T {} impl Small for One {}", tiny),
        ("type Uno = One; impl Small for Uno {}", tiny),
        ("impl Small for [u8] {}", &["one of <[ u8 ]>::size"]),
        // One leads to the next, in any order.
        (
            "impl<T: A> Small for T {} impl<T: B> A for T {} impl<T: C> B for T {}
            impl C for One {} trait A {} trait B {} trait C {}",
            tiny,
        ),
        (
            "impl<T: A> Small for T {} impl<T: Small> A for T {} impl A for One {} trait A {}",
            tiny,
        ),
        // We do not know who has this, or which type is meant.
        ("impl<T: Copy> Small for T {}", all),
        ("impl<T> Small for T {}", all),
        (
            "impl<T: Table> Small for T::Row {} trait Table { type Row; }",
            all,
        ),
        ("impl Small for <Big as Table>::Row {}", all),
        ("", all),
    ] {
        check(&format!("{own} {code} {f}"), "size", expected);
    }
}

/// Nobody can tell what is in some macros, and then each type stays.
#[test]
fn a_macro_can_give_a_trait_to_a_type() {
    let own = "trait Num { fn size(&self); } trait Small: Num {} struct One;
        impl Num for One { fn size(&self) {} } impl Small for One {}";
    let big = "impl Num for Big { fn size(&self) {} }";
    let f = "fn f<S: Small>(at: S) { at.size(); }";
    let one = &["one of One::size"][..];
    let both = &["one of Big::size", "one of One::size"][..];
    for (code, expected) in [
        ("struct Big;", one),
        ("#[derive(Debug, Clone)] struct Big;", one),
        (
            "struct Big; macro_rules! hi { ($x:expr) => { $x } } fn g() { hi!(Big); }",
            one,
        ),
        (
            "struct Big; lazy_static! { static ref ALL: Vec<Big> = Vec::new(); }",
            one,
        ),
        (
            "struct Big; macro_rules! small { ($t:ty) => { impl Small for $t {} } } small!(Big);",
            both,
        ),
        (
            "struct Big; macro_rules! small { () => { impl Small for Big {} } } small!();",
            both,
        ),
        ("struct Big; other::small!(Big);", both),
        ("struct Big; other::make! { impl for Big, One }", both),
        (
            "mod own { pub use other::small; } #[derive(own::Little)] struct Big;",
            both,
        ),
        ("#[crate::own::little] struct Big;", both),
        ("#[cfg(unix)] impl Small for Big {} struct Big;", both),
    ] {
        check(&format!("{own} {code} {big} {f}"), "size", expected);
    }
    // The macro has the method too.
    let code = "trait Num { fn size(&self); } trait Small: Num {} struct One; struct Big;
        macro_rules! num { ($t:ty) => { impl Num for $t { fn size(&self) {} } } } num!(One);
        impl Num for Big { fn size(&self) {} } impl Small for One {}";
    let found = goes_to(&format!("{code} {f}"), "size");
    assert_eq!(found, ["one of <$t>::size"]);
}

/// Two traits with one name are still two, and one file can be in several packages.
#[test]
fn the_trait_that_is_asked_for_is_the_right_one() {
    let lib = "mod num; mod a; mod b;";
    let num = "pub trait Num { fn size(&self); } pub trait Small: Num {}
        pub struct One; impl Num for One { fn size(&self) {} } impl Small for One {}
        pub fn f<S: Small>(at: S) { at.size(); }";
    let a = "use crate::num::Num; pub struct Big; impl Num for Big { fn size(&self) {} }";
    let b = "pub trait Small {} impl Small for super::a::Big {}";
    let files = [
        ("src/lib.rs", lib),
        ("src/main.rs", "mod num; fn main() {}"),
        ("src/num.rs", num),
        ("src/a.rs", a),
        ("src/b.rs", b),
    ];
    let one = "one of num::One::size or main::num::One::size 2";
    assert_eq!(targets(&files, "size"), [one]);
}

/// A trait with very many types does not take long, and is not looked at in full.
#[test]
fn a_trait_can_have_thousands_of_types() {
    let types = (0..3_000).map(|n| {
        format!("struct S{n}; impl Num for S{n} {{ fn size(&self) {{}} }} impl Small for S{n} {{}}")
    });
    let calls = (0..3_000).map(|n| format!("fn g{n}<S: Small>(at: S) {{ at.size(); }}"));
    let code: Vec<String> = types.chain(calls).collect();
    let code = format!(
        "trait Num {{ fn size(&self); }} trait Small {{}} impl<T: Small> Num for T {{}}
        {} fn f<S: Small + Num>(at: S) {{ at.size(); }}",
        code.join("\n")
    );
    assert_eq!(goes_to(&code, "size").len(), 0);
}
