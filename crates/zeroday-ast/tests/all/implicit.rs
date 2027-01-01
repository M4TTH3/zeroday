//! Checks where code goes that does not name what it calls, such as `x.into()` and `x?`.

use zeroday_ast::{Certainty, Kind, Place, Project};

/// Every function of the project that the last function of some code goes to without a name for
/// it, such as `sure from 3` for the one in line 3. Checks that the way back says the same.
fn goes_to(code: &str) -> Vec<String> {
    let files = vec![("src/lib.rs".to_owned(), zeroday_rust::read(code.to_owned()))];
    let project = Project::new(files, Vec::new(), zeroday_libraries::known());
    let (id, file) = project.files().next().unwrap();
    let tree = &file.tree;
    // This one has its own language.
    let is_other = code.contains("rsx!");
    assert_eq!(tree.unread().is_empty(), !is_other, "{code}");
    let is_function = |&node: &_| matches!(tree.kind(node), Kind::Function { .. });
    let last = tree.nodes().filter(is_function);
    let last = last.max_by_key(|&node| tree.node(node).span.start).unwrap();
    let calls = project.calls();
    let mut found = Vec::new();
    // The name in a call is not one itself.
    let is_code = |&node: &_| node != last && !matches!(tree.kind(node), Kind::Path { .. });
    for node in tree.inside(last).filter(is_code) {
        let call = Place { file: id, node };
        let targets = calls.targets_of_call(&project, call);
        let mut sure = calls.sure_targets(&project, call);
        let how = match targets.certainty {
            Certainty::Sure => "sure",
            Certainty::OneOfFew => "one of",
            Certainty::SameName => "maybe",
        };
        for function in targets.functions {
            let callers = calls.callers(function).iter();
            let back: Vec<Certainty> = callers
                .filter(|caller| caller.call == call)
                .map(|caller| caller.certainty)
                .collect();
            let name = tree.kind(function.node).name().unwrap();
            assert_eq!(
                back,
                [targets.certainty],
                "{} {}",
                tree.text(name),
                tree.text(tree.node(node).span)
            );
            assert_eq!(sure.contains(&function), how == "sure", "{code}");
            sure.retain(|&other| other != function);
            let line = tree.line(tree.node(function.node).span.start);
            found.push(format!("{how} {} {line}", tree.text(name)));
        }
        assert!(sure.is_empty(), "{code}");
    }
    found
}

/// Checks each last function together with the code before it.
fn check(own: &str, all: &[(&str, &[&str])]) {
    for (code, expected) in all {
        assert_eq!(goes_to(&format!("{own}\n{code}")), *expected, "{code}");
    }
}

const MONEY: &str = "struct Money(u8); struct Page { price: Money, count: u8 } struct Id(Money);
    impl From<u8> for Money { fn from(x: u8) -> Money { Money(x) } }
    impl From<&str> for Money { fn from(x: &str) -> Money { todo!() } }
    impl TryFrom<u8> for Page { type Error = Id; fn try_from(x: u8) -> Result<Page, Id> { todo!() } }
    impl std::str::FromStr for Money { type Err = Id; fn from_str(x: &str) -> Result<Money, Id> { todo!() } }
    impl Money { fn pay(self, more: Money) {} } fn pay<T>(a: Money, b: T) {} enum Price { Fixed(Money), Old { was: Money } }";

#[test]
fn into_goes_to_the_from_of_the_type_that_it_has_to_give() {
    check(
        MONEY,
        &[
            ("fn f(x: u8) { let y: Money = x.into(); }", &["sure from 2"]),
            ("fn f(x: &str) -> Money { x.into() }", &["sure from 3"]),
            (
                "fn f(x: &str) -> Money { if x == \"\" { return x.into(); } match x { _ => todo!() } }",
                &["sure from 3"],
            ),
            (
                "fn f(x: u8) -> Money { match x { 1 => todo!(), _ => { x.into() } } }",
                &["sure from 2"],
            ),
            ("async fn f(x: u8) -> Money { x.into() }", &["sure from 2"]),
            (
                "fn f(x: u8) -> Result<Money, Id> { Ok(x.into()) }",
                &["sure from 2"],
            ),
            (
                "fn f(x: u8) -> Result<u8, Money> { Err(x.into()) }",
                &["sure from 2"],
            ),
            (
                "fn f(x: u8) -> Option<Box<Money>> { Some(Box::new(x.into())) }",
                &["sure from 2"],
            ),
            (
                "fn f(x: u8) { let g = |y: u8| -> Money { y.into() }; }",
                &["sure from 2"],
            ),
            (
                "fn f(x: u8) { Page { price: x.into(), count: 1 }; }",
                &["sure from 2"],
            ),
            (
                "fn f(x: u8) { Price::Old { was: x.into() }; }",
                &["sure from 2"],
            ),
            (
                "fn f(x: u8, mut page: Page) { page.price = x.into(); }",
                &["sure from 2"],
            ),
            (
                "fn f(x: u8) { Id(x.into()); Price::Fixed(x.into()); }",
                &["sure from 2", "sure from 2"],
            ),
            // These have a name themselves.
            (
                "fn f(x: u8) { pay(x.into(), 1); }",
                &["sure pay 6", "sure from 2"],
            ),
            (
                "fn f(x: u8, all: Money) { all.pay(x.into()); }",
                &["sure pay 6", "sure from 2"],
            ),
            // Nobody wrote down what `x` is.
            (
                "fn f() { let y: Money = make().into(); }",
                &["one of from 2", "one of from 3"],
            ),
            // It stays what it is, or is something else.
            ("fn f(x: Money) { let y: Money = x.into(); }", &[]),
            ("fn f(x: u16) { let y: Money = x.into(); }", &[]),
            ("fn f(x: u8) { let y: u64 = x.into(); }", &[]),
            ("fn f(x: u8) { let y = x.into(); }", &[]),
            ("fn f(x: u8) { other(x.into()); }", &[]),
        ],
    );
}

#[test]
fn a_text_goes_to_the_from_str_of_a_type() {
    check(
        MONEY,
        &[
            (
                "fn f(x: &str) { x.parse::<Money>(); }",
                &["sure from_str 5"],
            ),
            (
                "fn f(x: String) { let y: Money = x.trim().parse().unwrap(); }",
                &["sure from_str 5"],
            ),
            (
                "fn f(x: &str) -> Result<Money, Id> { x.parse() }",
                &["sure from_str 5"],
            ),
            (
                "fn f(x: &str) -> Option<Money> { Some(x.parse().ok()?) }",
                &["sure from_str 5"],
            ),
            (
                "fn f(x: &str) { pay(x.parse().map_err(|_| 1).unwrap(), 1); }",
                &["sure pay 6", "sure from_str 5"],
            ),
            (
                "fn f() { make().parse::<Money>(); }",
                &["one of from_str 5"],
            ),
            (
                "fn f(x: u8) -> Result<Page, Id> { x.try_into() }",
                &["sure try_from 4"],
            ),
            (
                "fn f(x: u8) { let y: Page = x.try_into().expect(\"small\"); }",
                &["sure try_from 4"],
            ),
            // Something else has this method.
            ("fn f(x: Id) { x.parse::<Money>(); }", &[]),
            ("fn f(x: &str) { x.parse::<u8>(); }", &[]),
        ],
    );
}

#[test]
fn a_question_mark_goes_to_the_from_of_the_error() {
    let own = "struct Bad; struct Worse; type Result<T> = std::result::Result<T, Worse>;
        impl From<Bad> for Worse { fn from(x: Bad) -> Worse { Worse } }
        impl From<std::fmt::Error> for Worse { fn from(x: std::fmt::Error) -> Worse { Worse } }
        fn bad() -> std::result::Result<u8, Bad> { todo!() } fn worse() -> Result<u8> { todo!() }";
    check(
        own,
        &[
            (
                "fn f(x: std::result::Result<u8, Bad>) -> Result<u8> { x? }",
                &["sure from 2"],
            ),
            (
                "async fn f() -> Result<u8> { bad()?; }",
                &["sure from 2", "sure bad 4"],
            ),
            ("fn f(x: Bad) -> Result<u8> { Err(x)? }", &["sure from 2"]),
            // It stays what it is.
            ("fn f() -> Result<u8> { worse()? }", &["sure worse 4"]),
            (
                "fn f(x: std::result::Result<u8, Bad>) -> std::result::Result<u8, Bad> { x? }",
                &[],
            ),
            // This one is not for the function.
            (
                "fn f(x: std::result::Result<u8, Bad>) -> Result<u8> { let y = || { x?; }; }",
                &[],
            ),
            (
                "fn f(x: std::result::Result<u8, Bad>) -> Result<u8> { async { x? } }",
                &[],
            ),
            // Any `?` could be one of these.
            ("fn f() -> Result<u8> { make()? }", &[]),
            ("fn f(x: Option<u8>) -> Option<u8> { x? }", &[]),
        ],
    );
}

/// Everything in `std::fs` and `std::io` has the same error.
#[test]
fn an_error_of_a_file_goes_to_its_from() {
    let own = "use std::{fs::{self, File}, io::{self, Read}}; struct One; struct Bad;
        impl From<io::Error> for One { fn from(x: io::Error) -> One { One } }
        impl From<Bad> for One { fn from(x: Bad) -> One { One } }
        fn load() -> io::Result<u8> { todo!() }";
    let file = &["sure from 2"][..];
    check(
        own,
        &[
            (
                "fn f() -> Result<u8, One> { std::fs::read(\"a\")?; Ok(1) }",
                file,
            ),
            (
                "fn f() -> Result<File, One> { Ok(File::open(\"a\")?) }",
                file,
            ),
            (
                "fn f(mut x: File, to: &mut [u8]) -> Result<usize, One> { Ok(x.read(to)?) }",
                file,
            ),
            (
                "async fn f() -> Result<(), One> { tokio::fs::write(\"a\", \"b\").await?; Ok(()) }",
                file,
            ),
            (
                "fn f() -> Result<u8, One> { Ok(load()?) }",
                &["sure from 2", "sure load 4"],
            ),
            // These have another error, or stay what they are.
            (
                "fn f(x: Result<u8, Bad>) -> Result<u8, One> { Ok(x?) }",
                &["sure from 3"],
            ),
            (
                "fn f() -> io::Result<Vec<u8>> { Ok(fs::read(\"a\")?) }",
                &[],
            ),
            (
                "fn f() -> Result<u8, One> { own::fs::read(\"a\")?; Ok(1) }",
                &[],
            ),
            (
                "fn f(x: &mut std::fmt::Formatter) -> Result<(), One> { x.write_str(\"a\")?; Ok(()) }",
                &[],
            ),
        ],
    );
}

/// Web servers often have one error for all others.
#[test]
fn any_error_goes_to_a_from_that_takes_all() {
    let own = "struct Fault; struct Bad; trait Load { fn load(&self) -> Result<u8, Fault>; }
        impl<E> From<E> for Fault where E: Into<anyhow::Error> { fn from(x: E) -> Fault { Fault } }
        fn fault() -> Result<u8, Fault> { todo!() }";
    let sure = &["sure from 2"][..];
    let maybe = &["one of from 2"][..];
    check(
        own,
        &[
            (
                "fn f() -> Result<(), Fault> { std::fs::read(\"a\")?; Ok(()) }",
                sure,
            ),
            (
                "fn f(x: Result<u8, Bad>) -> Result<u8, Fault> { Ok(x?) }",
                sure,
            ),
            (
                "fn f(to: &str) -> Result<(), Fault> { http::get(to)?; Ok(()) }",
                sure,
            ),
            (
                "async fn f(db: http::Client, to: &str) -> Result<(), Fault> { db.get(to).send().await?; Ok(()) }",
                sure,
            ),
            // These could already have the right error.
            (
                "fn f() -> Result<(), Fault> { http::get(|| fault())?; Ok(()) }",
                &["one of from 2", "sure fault 3"],
            ),
            ("fn f() -> Result<(), Fault> { make()?; Ok(()) }", maybe),
            (
                "fn f<T: Load>(x: T) -> Result<(), Fault> { x.other()?; Ok(()) }",
                maybe,
            ),
            (
                "fn f(x: &str) -> Result<(), Fault> { let y: Own = x.parse()?; Ok(()) }",
                maybe,
            ),
            (
                "fn f(x: u8) -> Result<(), Fault> { let y: Own = lib::try_from(x)?; Ok(()) }",
                maybe,
            ),
            // And these do.
            (
                "fn f() -> Result<u8, Fault> { Ok(fault()?) }",
                &["sure fault 3"],
            ),
            (
                "fn f(x: Result<u8, Fault>) -> Result<u8, Fault> { Ok(x?) }",
                &[],
            ),
            // Another error for the function.
            (
                "fn f() -> Result<(), Bad> { std::fs::read(\"a\")?; Ok(()) }",
                &[],
            ),
        ],
    );
}

#[test]
fn a_text_goes_to_the_fmt_of_its_values() {
    let own = "use std::{fmt::{self, *}, sync::Arc}; struct Id; struct Other;
        impl Display for Id { fn fmt(&self, f: &mut Formatter) -> Result { todo!() } }
        impl fmt::Debug for Id { fn fmt(&self, f: &mut Formatter) -> Result { todo!() } }
        impl Other { fn to_string(&self) -> String { todo!() } }";
    check(
        own,
        &[
            ("fn f(x: Id) { x.to_string(); }", &["sure fmt 2"]),
            ("fn f(x: &Arc<Id>) { x.to_string(); }", &["sure fmt 2"]),
            ("fn f(x: Id) { format!(\"{x}\"); }", &["sure fmt 2"]),
            (
                "fn f(x: Id) { println!(\"{:?} {}\", x, 1); }",
                &["sure fmt 3"],
            ),
            (
                "fn f(x: Id) { panic!(\"{} {x:?}\", x); }",
                &["sure fmt 2", "sure fmt 3"],
            ),
            (
                "fn f(x: Id) { log::info!(\"{y:>8}\", y = &x); }",
                &["sure fmt 2"],
            ),
            ("fn f(x: Id) { vec![\"{}\", x]; }", &[]),
            (
                "fn f(x: Id, y: u8) { format!(\"{y}\", ); y.to_string(); }",
                &[],
            ),
            (
                "fn f(x: Other) { x.to_string(); format!(\"{x}\"); }",
                &["sure to_string 4"],
            ),
            ("fn f<T: Display>(x: T) { format!(\"{x}\"); }", &[]),
        ],
    );
}

#[test]
fn signs_and_loops_go_to_their_methods() {
    let own = "struct Id; struct Grid; struct Steps;
        impl PartialEq for Id { fn eq(&self, other: &Id) -> bool { true } }
        impl PartialOrd for Id { fn partial_cmp(&self, other: &Id) -> Option<Ordering> { None } }
        impl Iterator for Steps { type Item = u8; fn next(&mut self) -> Option<u8> { None } }
        impl IntoIterator for Grid { type Item = u8; type IntoIter = Steps; fn into_iter(self) -> Steps { Steps } }
        impl IntoIterator for &Grid { type Item = u8; type IntoIter = Steps; fn into_iter(self) -> Steps { Steps } }";
    check(
        own,
        &[
            ("fn f(x: Id, y: Id) { x == y; }", &["sure eq 2"]),
            ("fn f(x: &Id, y: &Id) -> bool { x != y }", &["sure eq 2"]),
            ("fn f(x: Id, y: Id) { x >= y; }", &["sure partial_cmp 3"]),
            ("fn f(x: Id, y: u8) { x == y; y == 1; }", &[]),
            ("fn f(x: Steps) { for y in x {} }", &["sure next 4"]),
            (
                "fn f(mut x: Steps) { for y in &mut x {} }",
                &["sure next 4"],
            ),
            (
                "fn f(x: Grid) { for y in x {} }",
                &["sure next 4", "sure into_iter 5"],
            ),
            (
                "fn f(x: Grid) { for y in &x {} }",
                &["sure next 4", "sure into_iter 6"],
            ),
            ("fn f(x: Vec<Grid>) { for y in x {} for y in 0..3 {} }", &[]),
        ],
    );
}

#[test]
fn an_await_goes_to_the_poll_of_an_own_future() {
    let own = "struct Task(u8); struct Plan; struct Id(u8);
        impl std::future::Future for Task { type Output = Id; fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<Id> { todo!() } }
        impl IntoFuture for Plan { type Output = Id; type IntoFuture = Task; fn into_future(self) -> Task { Task(1) } }
        impl Id { fn save(&self) {} }";
    check(
        own,
        &[
            ("async fn f(x: Task) { x.await; }", &["sure poll 2"][..]),
            (
                "async fn f(mut x: Task) { (&mut x).await; }",
                &["sure poll 2"],
            ),
            (
                "async fn f(x: Pin<Box<Task>>) { x.await; }",
                &["sure poll 2"],
            ),
            (
                "async fn f() { let x = Task(1); x.await; }",
                &["sure poll 2"],
            ),
            (
                "async fn f(x: Task) { x.await.save(); }",
                &["sure save 4", "sure poll 2"],
            ),
            (
                "async fn f(x: Plan) { x.await; }",
                &["sure poll 2", "sure into_future 3"],
            ),
            ("fn f(x: Task) { tokio::spawn(x); }", &["sure poll 2"]),
            (
                "async fn f(x: Task) { tokio::time::timeout(TIME, x).await; }",
                &["sure poll 2"],
            ),
            (
                "async fn f(x: Task, y: Vec<u8>) { tokio::join!(x, y); }",
                &["sure poll 2"],
            ),
            // Nobody waits for it here.
            ("fn f(x: Task) { keep(x); }", &[]),
            ("async fn f(x: Vec<Task>) { x.await; }", &[]),
            ("async fn f() { lib::load().await; }", &[]),
            ("async fn f(x: Id) { x.await; }", &[]),
        ],
    );
}

#[test]
fn a_derived_default_goes_to_the_one_of_each_field() {
    let own = "struct Id; #[derive(Default)] struct Page { id: Id, all: Vec<Id>, one: Option<Id> }
        impl Default for Id { fn default() -> Id { Id } }
        #[derive(Default)] struct Book { page: std::sync::Arc<Page>, next: Vec<Book> } struct Bare;
        #[derive(Default)] enum Kind { #[default] Small, Large(Id) }";
    check(
        own,
        &[
            ("fn f() { Page::default(); }", &["sure default 2"]),
            ("fn f() { Book::default(); }", &["sure default 2"]),
            ("fn f() -> Page { Default::default() }", &["sure default 2"]),
            (
                "fn f() { let x: Id = Default::default(); }",
                &["sure default 2"],
            ),
            (
                "fn f() { Page { all: vec![], ..Default::default() }; }",
                &["sure default 2"],
            ),
            (
                "fn f() { Kind::default(); Bare::default(); u8::default(); }",
                &[],
            ),
        ],
    );
}

/// Only those who call `make` say what its `id` is.
#[test]
fn into_of_an_input_goes_to_what_the_callers_give() {
    let own = "struct Id; struct Key; struct S; impl From<Key> for Id { fn from(key: Key) -> Self { Id } }
        impl From<&str> for Id { fn from(text: &str) -> Self { Id } } impl TryFrom<Key> for S { type Error = Id; fn try_from(key: Key) -> Result<S, Id> { todo!() } }
        impl TryFrom<u8> for S { type Error = Id; fn try_from(key: u8) -> Result<S, Id> { todo!() } } trait Make { fn make(id: impl Into<Id>); } trait Named {}";
    let make = "fn make(id: impl Into<Id>) { let id: Id = id.into(); }";
    let both = &["one of from 1", "one of from 2"][..];
    let method = "impl S { fn make(&self, id: impl Into<Id>) { let id: Id = id.into(); } }";
    let others: String = (0..100)
        .map(|n| format!("struct T{n}; impl T{n} {{ fn make(&self, id: u8) {{}} }} "))
        .collect();
    for (callers, make, expected) in [
        ("fn a(id: Id) { make(id) }", make, &[][..]),
        ("fn a(key: Key) { make(key) }", make, &["sure from 1"]),
        ("fn a() { make(\"a\") }", make, &["sure from 2"]),
        (
            "fn a(key: Key) { make(key) }",
            "fn make<T: Into<Id>>(id: T) { let id: Id = id.into(); }",
            &["sure from 1"],
        ),
        (
            "fn a(key: Key) { make(key) }",
            "fn make<T>(id: T) where T: Into<Id> { let id: Id = id.into(); }",
            &["sure from 1"],
        ),
        (
            "fn a(key: Key) { make(1, key) }",
            "fn make(n: u8, id: impl TryInto<S>) { let id: S = id.try_into().unwrap(); }",
            &["sure try_from 2"],
        ),
        // The order of the traits does not matter.
        (
            "fn a(key: Key) { make(key) }",
            "fn make(id: impl Clone + Into<Id>) { let id: Id = id.into(); }",
            &["sure from 1"],
        ),
        (
            "fn a(id: impl Clone + Into<Id>) { let other = id; make(other) }",
            make,
            both,
        ),
        (
            "fn a(id: impl Named + Into<Id>) { let other = id; make(other) }",
            make,
            both,
        ),
        // One `*` of a `&&str` is a `&str`.
        (
            "const NAMES: &[&str] = &[\"a\"]; fn a() { for name in NAMES { make(*name) } }",
            make,
            &["sure from 2"],
        ),
        (
            "fn a(names: HashMap<u8, &str>) { make(names.get(&1).copied().unwrap()) }",
            make,
            &["sure from 2"],
        ),
        (
            "fn a(name: &String) { make(&**name) }",
            make,
            &["sure from 2"],
        ),
        // Nobody writes down what `id` is after it.
        (
            "fn a(key: Key) { make(key) }",
            "fn make(id: impl Into<Id>) { let id = id.into(); }",
            &["sure from 1"],
        ),
        (
            "fn a(key: Key) { make(key) }",
            "fn make<T>(id: T) where T: Clone + Into<Id> { let id = id.clone().into(); }",
            both,
        ),
        (
            "fn a(key: Key) { b(key) } fn b(id: impl Into<Id>) { let id = id.into(); make(id) }",
            make,
            &[],
        ),
        (
            "fn a(key: Key) { make(key) }",
            "fn make<T: Into<Id> + Into<S>>(id: T) { let id = id.into(); }",
            &[],
        ),
        // Not everybody goes there.
        (
            "fn a(key: Key, id: Id) { make(key); make(id) }",
            make,
            &["one of from 1"],
        ),
        ("fn a(key: Key) { make(key); make(\"a\") }", make, both),
        // The name of the type is the same, but not the `from`.
        (
            "impl From<&Key> for Id { fn from(key: &Key) -> Self { Id } } fn a(key: Key) { make(&key); make(key) }",
            make,
            &["one of from 1", "one of from 4"],
        ),
        // Somebody passes it on, also in a circle.
        (
            "fn a(key: Key) { b(key) } fn b(id: impl Into<Id>) { make(id) }",
            make,
            &["sure from 1"],
        ),
        (
            "fn a(key: Key) { make(key) } fn b(id: impl Into<Id>) { make(id) }",
            "fn make(id: impl Into<Id>) { if x { b(id) } else { let id: Id = id.into(); } }",
            &["sure b 4", "sure from 1"],
        ),
        (
            "fn a(s: S, key: Key) { s.make(key) }",
            "impl S { fn make(&self, id: impl Into<Id>) { let id: Id = id.into(); } }",
            &["sure from 1"],
        ),
        // Nobody can clone what a lock gives, so this is a `Key`.
        (
            "fn a(key: &std::sync::Mutex<Key>) { make(key.lock().unwrap().clone()) }",
            make,
            &["sure from 1"],
        ),
        // A `Box` never leads to an `Id`, so there is something that we do not see.
        ("fn a(key: Box<S>) { make(key) }", make, both),
        // Nobody can say what comes in.
        ("", make, both),
        // It has the trait, but it is no `&dyn Named`.
        (
            "impl From<&dyn Named> for Id { fn from(name: &dyn Named) -> Self { Id } }",
            "fn make(id: impl Named + Into<Id>) { let id: Id = id.into(); }",
            &["one of from 1", "one of from 2", "one of from 4"],
        ),
        ("fn a() { make(lib::load()) }", make, both),
        (
            "fn a(keys: Vec<Key>) { keys.into_iter().map(make) }",
            make,
            both,
        ),
        ("fn a(key: Key) { make(key); lib::run(make) }", make, both),
        (
            "fn a(key: Key) { make(key) } macro_rules! m { ($x:expr) => { make($x) } }",
            make,
            both,
        ),
        // Other packages can call these.
        (
            "fn a(key: Key) { make(key) }",
            "pub fn make(id: impl Into<Id>) { let id: Id = id.into(); }",
            both,
        ),
        (
            "fn a(key: Key) { S::make(key) }",
            "impl Make for S { fn make(id: impl Into<Id>) { let id: Id = id.into(); } }",
            both,
        ),
        (
            "fn a<L: Load>(id: Id) { L::make(id) }",
            "trait Load { fn make(id: impl Into<Id>) { let id: Id = id.into(); } }",
            both,
        ),
        // These call it too, in code that is only text for us.
        (
            "fn a(id: Id) { make(id); rsx! { div { onclick: move |_| make(id), \"a\" } } }",
            make,
            both,
        ),
        (
            "fn a(id: Id) { make(id) } struct Args { #[arg(value_parser = make)] id: Id }",
            make,
            both,
        ),
        // Too many for one look, or for a list of all with this name.
        (&"fn a(id: Id) { make(id) } ".repeat(201), make, both),
        (
            &format!("{others} fn a(s: S, id: Id) {{ s.make(id); load().make(id) }}"),
            method,
            both,
        ),
        ("fn a(s: S, id: Id) { s.make(id) }", method, &[]),
    ] {
        let code = format!("{own}\n{callers}\n{make}");
        assert_eq!(goes_to(&code), expected, "{callers} {make}");
    }
}

/// Only the first few that a call can go to are kept. The one that a caller means has to be there.
#[test]
fn an_into_with_many_types_goes_to_the_one_of_the_caller() {
    let own: String = (1..=40)
        .map(|n| {
            format!("struct K{n}; impl From<K{n}> for Id {{ fn from(k: K{n}) -> Id {{ Id }} }}\n")
        })
        .collect();
    let own = own + "struct Id; impl From<String> for Id { fn from(k: String) -> Id { Id } }\n";
    let make = "fn make(id: impl Into<Id>) { let id: Id = id.into(); }";
    for (callers, expected) in [
        ("fn a(k: K1) { make(k) }", &["sure from 1"][..]),
        ("fn a(k: K40) { make(k) }", &["sure from 40"]),
        ("fn a(k: String) { make(k) }", &["sure from 41"]),
        ("fn a(k: Id) { make(k) }", &[]),
        (
            "fn a(k: K30, s: String) { make(k); make(s) }",
            &["one of from 30", "one of from 41"],
        ),
    ] {
        assert_eq!(goes_to(&format!("{own}{callers} {make}")), expected);
    }
    // The type of the first one is one that we got wrong. The others still know theirs.
    let code = format!("{own}struct S; fn a(b: Box<S>, k: K30) {{ make(b); make(k) }} {make}");
    let found = goes_to(&code);
    assert_eq!(found.len(), 16);
    assert!(found.contains(&"one of from 30".to_owned()), "{found:?}");
    // Others can call it with any type.
    let code = format!("{own}fn a(k: K30, s: String) {{ make(k); make(s) }} pub {make}");
    let found = goes_to(&code);
    assert_eq!(found.len(), 16);
    for wanted in ["one of from 30", "one of from 41"] {
        assert!(found.contains(&wanted.to_owned()), "{found:?}");
    }
}

/// The standard library has more of these than the project.
#[test]
fn into_a_type_of_a_library() {
    let own = "struct Key; impl From<Key> for String { fn from(k: Key) -> String { x() } }";
    let make = "fn make(id: impl Into<String>) { let id: String = id.into(); }";
    for (callers, expected) in [
        ("fn a() { make(\"a\") }", &[][..]),
        ("fn a(k: Key) { make(k) }", &["sure from 1"]),
        ("fn a(k: Key) { make(k); make(\"a\") }", &["one of from 1"]),
    ] {
        assert_eq!(goes_to(&format!("{own}{callers} {make}")), expected);
    }
}

#[test]
fn an_into_of_a_tuple_goes_to_the_one_with_as_many_parts() {
    let own = "struct Id; impl From<()> for Id { fn from(x: ()) -> Id { Id } }
        impl From<(u8, u8)> for Id { fn from(x: (u8, u8)) -> Id { Id } }
        impl From<(u8, u8, u8)> for Id { fn from(x: (u8, u8, u8)) -> Id { Id } }";
    check(
        own,
        &[
            ("fn f() { let y: Id = ().into(); }", &["sure from 1"]),
            // Nobody wrote down which numbers these are.
            ("fn f() { let y: Id = (1, 2).into(); }", &["one of from 2"]),
            (
                "fn f(a: u8) { let y: Id = (a, a, a).into(); }",
                &["sure from 3"],
            ),
        ],
    );
}

/// Nobody writes `.await` for these.
#[test]
fn a_runtime_polls_what_it_gets() {
    let own = "struct Task(u8); impl Future for Task { type Output = u8; fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<u8> { todo!() } }
        struct Own; impl Own { fn instrument(self, span: u8) -> u8 { 1 } }";
    check(
        own,
        &[
            (
                "fn f() { tokio::spawn(Task(1).instrument(span())); }",
                &["sure poll 1"],
            ),
            (
                "async fn f() { Task(1).in_current_span().boxed().await }",
                &["sure poll 1"],
            ),
            (
                "async fn f() { let task = Task(1).instrument(span()); task.await }",
                &["sure poll 1"],
            ),
            (
                "async fn f(task: Task) { let mut task = task.fuse(); futures::select! { x = task => {} } }",
                &["sure poll 1"],
            ),
            // It is a method like others here.
            (
                "async fn f(own: Own) { own.instrument(1).await }",
                &["sure instrument 2"],
            ),
            (
                "async fn f(mut task: Task) { tokio::select! { _ = &mut task => {} _ = lib::other() => {} } }",
                &["sure poll 1"],
            ),
            (
                "async fn f(task: Task) { tokio::select! { x = task, if is_open => { g(x) } else => {} } }",
                &["sure poll 1"],
            ),
            // This only looks at it.
            ("fn f(task: Task) { if let Task(1) = task {} }", &[]),
        ],
    );
}
