//! Checks which type a value has. The code comes from the Rust reader.

use zeroday_ast::{Kind, NodeId, Place, Project, Type};

/// A type as somebody would write it, such as `Vec<u8>`.
fn shown(ty: &Type) -> String {
    let args: Vec<String> = ty.args.iter().map(shown).collect();
    match args.is_empty() {
        true => ty.name.clone(),
        false => format!("{}<{}>", ty.name, args.join(", ")),
    }
}

/// What is in `see(..)`, or else the last thing in the function `f`.
fn wanted(project: &Project) -> Place {
    let (file, source) = project.files().next().unwrap();
    let tree = &source.tree;
    let seen = tree.nodes().find_map(|id| match tree.kind(id) {
        Kind::Call { callee, args } if tree.text(tree.node(*callee).span) == "see" => Some(args[0]),
        _ => None,
    });
    let body = tree.nodes().find_map(|id| match *tree.kind(id) {
        Kind::Function { name, body, .. } if tree.text(name) == "f" => body,
        _ => None,
    });
    let last = || match tree.kind(body.unwrap()) {
        Kind::Block { value, body, .. } => value.or(body.last().copied()),
        _ => None,
    };
    let node = seen.or_else(last).unwrap();
    Place { file, node }
}

fn project(code: &str) -> Project {
    let tree = zeroday_rust::read(code.to_owned());
    assert_eq!(tree.unread(), [], "{code}");
    Project::new(
        vec![("src/lib.rs".to_owned(), tree)],
        Vec::new(),
        zeroday_libraries::known(),
    )
}

/// The type of the last thing in `f`, for a rule. `-` if it is not known.
fn type_in(code: &str) -> String {
    let project = project(code);
    let ty = project.outer_type_of(wanted(&project));
    ty.map_or("-".to_owned(), |ty| shown(&ty))
}

#[test]
fn a_constructor_says_the_type() {
    let start = "use std::{collections::{HashMap, HashSet}, ffi::CString, fs::File, path::PathBuf};
        use regex::Regex;
        struct Id(u8); struct Unit; enum Shape { Dot, Circle(u8) } struct Page<T>(T);
        impl From<u8> for Id { fn from(id: u8) -> Self { Id(id) } }
        fn load() -> other::Fallible<Id> { todo!() }
        fn f(text: String, ids: Vec<u64>, on: bool) {";
    check(
        start,
        &[
            // The same type again.
            ("PathBuf::from(\"a\")", "std::path::PathBuf"),
            ("std::path::PathBuf::from(make())", "std::path::PathBuf"),
            ("String::from(\"a\")", "String"),
            ("String::new()", "String"),
            ("u64::from(make())", "u64"),
            ("u32::from_be_bytes(make())", "u32"),
            ("char::from(1_u8)", "char"),
            ("std::time::Instant::now()", "std::time::Instant"),
            ("Regex::new(\"a\")", "Result<regex::Regex, (error)>"),
            ("Id::from(1)", "crate::Id"),
            // With what is in it.
            ("Vec::<u8>::new()", "Vec<u8>"),
            ("Vec::<u8>::with_capacity(1)", "Vec<u8>"),
            ("Vec::with_capacity(1)", "Vec"),
            (
                "HashMap::<u8, Vec<u64>>::new()",
                "std::collections::HashMap<u8, Vec<u64>>",
            ),
            ("Vec::from([1_u8, 2])", "Vec<u8>"),
            ("HashSet::from([1_u8, 2])", "std::collections::HashSet<u8>"),
            (
                "HashMap::from([(1_u8, text)])",
                "std::collections::HashMap<u8, String>",
            ),
            ("Vec::from_iter(ids.iter())", "Vec<u64>"),
            ("Vec::from_iter::<Other>(make())", "Vec"),
            ("Box::new(1_u8)", "Box<u8>"),
            ("Box::new(make())", "Box<unknown>"),
            ("std::sync::Mutex::new(ids)", "std::sync::Mutex<Vec<u64>>"),
            // One that can go wrong.
            ("CString::new(\"a\")", "Result<std::ffi::CString, (error)>"),
            ("CString::new(\"a\").unwrap()", "std::ffi::CString"),
            ("File::open(\"a\")?", "std::fs::File"),
            ("String::from_utf8(make())?", "String"),
            ("String::from_utf8_lossy(make())", "std::borrow::Cow<str>"),
            ("u8::try_from(1).unwrap_or(2)", "u8"),
            ("u8::from_str_radix(&text, 16)?", "u8"),
            // For a library we only see that when somebody opens it.
            ("Regex::new(\"a\")?", "regex::Regex"),
            ("Regex::new(\"a\").unwrap()", "regex::Regex"),
            ("Regex::new(\"a\").map_err(change)?", "regex::Regex"),
            ("Regex::new(\"a\").is_ok()", "bool"),
            ("load()?", "-"),
            // Names that are values.
            ("Unit", "crate::Unit"),
            ("Shape::Dot", "crate::Shape"),
            ("Shape::Circle(1)", "crate::Shape"),
            ("None", "Option<unknown>"),
            ("u32::MAX", "u32"),
            ("Err(Id(1))", "Result<unknown, crate::Id>"),
            // Each part says what the others leave out.
            ("if on { None } else { Some(text) }", "Option<String>"),
            (
                "match ids.len() { 0 => Err(Id(1)), _ => Ok(text) }",
                "Result<String, crate::Id>",
            ),
            // These are no constructors, or we do not know them.
            ("regex::escape(\"a\")", "-"),
            ("Regex::other(\"a\")", "-"),
            ("module::new()", "-"),
        ],
    );
}

#[test]
fn a_future_has_a_type_of_its_own() {
    let start = "use std::future::Future; use futures::future::BoxFuture;
        struct User { id: i64 } struct Store;
        async fn load() -> Result<User, Bad> { todo!() }
        async fn run() {}
        async fn unclear() -> Made { todo!() }
        fn later() -> impl Future<Output = User> + Send { async { todo!() } }
        fn boxed() -> Box<dyn Future<Output = User> + Send> { todo!() }
        fn short<'a>() -> BoxFuture<'a, User> { todo!() }
        fn plain() -> User { todo!() }
        impl Store { async fn first(&self) -> Option<User> { todo!() } }
        trait Load { async fn load(&self) -> User; }
        async fn f<A, B: Future<Output = User> + Send, C: Fn() -> D, D: Future<Output = u8>>(
            store: Store, all: &dyn Load, a: A, b: B, c: C, d: D, text: String,
        ) where A: Send + Future<Output = Option<u8>> {";
    let of_user = "std::future::Future<crate::User>";
    check(
        start,
        &[
            // Before somebody waits for it.
            ("load()", "std::future::Future<Result<crate::User, Bad>>"),
            ("run()", "std::future::Future<(tuple)>"),
            ("later()", of_user),
            ("async { plain() }", of_user),
            ("async move { let user = plain(); user }", of_user),
            ("async { make() }", "std::future::Future<unknown>"),
            ("store.first()", "std::future::Future<Option<crate::User>>"),
            ("a", "std::future::Future<Option<u8>>"),
            ("b", of_user),
            ("c", "<C>"),
            ("later().boxed()", of_user),
            ("later().instrument(span)", of_user),
            ("load().map(|it| it.is_ok())", "std::future::Future<bool>"),
            (
                "tokio::fs::File::open(text)",
                "std::future::Future<Result<tokio::fs::File, std::io::Error>>",
            ),
            // And after.
            ("load().await", "Result<crate::User, Bad>"),
            ("load().await?.id", "i64"),
            ("later().await.id", "i64"),
            ("boxed().await.id", "i64"),
            ("short().await.id", "i64"),
            ("store.first().await.unwrap().id", "i64"),
            ("all.load().await.id", "i64"),
            ("a.await", "Option<u8>"),
            ("b.await.id", "i64"),
            ("d.await", "u8"),
            ("let task = load(); task.await?.id", "i64"),
            ("let task = async { plain() }; task.await.id", "i64"),
            ("(async { plain() }).await.id", "i64"),
            ("tokio::fs::File::open(text).await?", "tokio::fs::File"),
            ("other::Client::new(text).await?", "other::Client"),
            // We cannot know these.
            ("unclear().await", "Made"),
            ("make().await", "-"),
            ("plain().await", "-"),
            ("c.await", "-"),
        ],
    );
}

#[test]
fn a_guard_says_which_lock_it_is_from() {
    let start = "use std::{cell::RefCell, sync::{Arc, Mutex, RwLock}};
        struct User { id: i64 } struct State; impl State { fn unwrap(&self) -> User { todo!() } }
        struct Own(u8); impl Own { fn lock(&self) -> User { todo!() } }
        struct S {
            user: Mutex<User>, all: Arc<RwLock<Vec<User>>>, cell: RefCell<User>, own: Mutex<Own>,
            waits: tokio::sync::Mutex<User>, reads: Arc<tokio::sync::RwLock<User>>,
            quick: parking_lot::Mutex<User>, state: Mutex<State>, maybe: parking_lot::Mutex<Option<User>>,
            nobody: other::Mutex<User>, map: dashmap::DashMap<u8, User>,
        }
        async fn f(s: S, short: Lock<User>, m: &mut Mutex<User>) {";
    check(
        start,
        &[
            // One of the standard library can fail.
            (
                "s.user.lock()",
                "Result<std::sync::MutexGuard<crate::User>, (error)>",
            ),
            (
                "s.user.lock().unwrap()",
                "std::sync::MutexGuard<crate::User>",
            ),
            ("s.user.lock().unwrap().id", "i64"),
            ("s.user.lock()?.id", "i64"),
            ("s.user.lock().unwrap_or_else(|e| e.into_inner()).id", "i64"),
            (
                "s.user.lock().unwrap_or_else(std::sync::PoisonError::into_inner).id",
                "i64",
            ),
            (
                "if let Ok(user) = s.user.try_lock() { see(user) }",
                "std::sync::MutexGuard<crate::User>",
            ),
            (
                "match s.user.lock() { Ok(user) => user, Err(e) => e.into_inner() }.id",
                "i64",
            ),
            (
                "s.all.read().unwrap()",
                "std::sync::RwLockReadGuard<Vec<crate::User>>",
            ),
            ("s.all.write().unwrap()[0].id", "i64"),
            ("s.all.read().unwrap().clone()", "Vec<crate::User>"),
            ("s.user.into_inner().unwrap()", "crate::User"),
            ("m.get_mut().unwrap().id", "i64"),
            // `unwrap` and `lock` of what is in there are not meant.
            (
                "s.state.lock().unwrap()",
                "std::sync::MutexGuard<crate::State>",
            ),
            ("s.state.lock().unwrap().unwrap().id", "i64"),
            ("s.own.lock().unwrap()", "std::sync::MutexGuard<crate::Own>"),
            // These cannot.
            ("s.cell.borrow()", "std::cell::Ref<crate::User>"),
            ("s.cell.borrow_mut().id", "i64"),
            ("s.cell.try_borrow()?", "std::cell::Ref<crate::User>"),
            ("s.quick.lock()", "parking_lot::MutexGuard<crate::User>"),
            (
                "s.quick.try_lock()",
                "Option<parking_lot::MutexGuard<crate::User>>",
            ),
            ("s.quick.lock().id", "i64"),
            ("s.maybe.lock().as_ref().unwrap().id", "i64"),
            // For these somebody has to wait.
            (
                "s.waits.lock()",
                "std::future::Future<tokio::sync::MutexGuard<crate::User>>",
            ),
            ("s.waits.lock().await.id", "i64"),
            ("s.waits.blocking_lock().id", "i64"),
            ("s.waits.try_lock()?.id", "i64"),
            (
                "s.reads.read_owned().await",
                "tokio::sync::OwnedRwLockReadGuard<crate::User>",
            ),
            // Nobody says whether this can fail.
            ("s.nobody.lock()", "MutexGuard<crate::User>"),
            ("s.nobody.lock().id", "i64"),
            ("s.nobody.lock().unwrap().id", "i64"),
            ("short.lock()", "-"),
        ],
    );
    for lock in ["std::sync", "other"] {
        let code = format!(
            "struct State; impl State {{ fn unwrap(&self) {{}} }}
            fn f(s: &{lock}::Mutex<State>) {{ s.lock().unwrap() }}"
        );
        let project = project(&code);
        let names = project.full_names(wanted(&project));
        assert!(
            !names.contains(&"crate::State::unwrap".to_owned()),
            "{names:?}"
        );
    }
}

/// A `DashMap` lends out each value together with a lock.
#[test]
fn a_map_that_many_can_use() {
    const VALUE: &str = "std::sync::Arc<crate::User>";
    let start =
        "use std::sync::Arc; use dashmap::{DashMap, mapref::one::Ref}; struct User { id: i64 }
        struct S { users: DashMap<String, Arc<User>>, all: Arc<DashMap<u8, User>> }
        fn f(s: &S, one: Ref<String, User>) {";
    check(
        start,
        &[
            ("s.users.get(\"a\").unwrap().value()", VALUE),
            ("s.users.get(\"a\").unwrap().clone()", VALUE),
            ("s.users.get_mut(\"a\")?.value_mut()", VALUE),
            (
                "s.users.get(\"a\").map(|user| user.clone()).unwrap()",
                VALUE,
            ),
            ("s.users.entry(x()).or_insert_with(|| x())", VALUE),
            ("s.users.iter().next().unwrap().value()", VALUE),
            ("s.users.insert(x(), x()).unwrap()", VALUE),
            ("s.users.remove(\"a\").unwrap().0", "String"),
            ("s.users.remove(\"a\").unwrap().1", VALUE),
            ("s.users.contains_key(\"a\")", "bool"),
            ("s.users.len()", "usize"),
            ("s.all.get(&1).unwrap().id", "i64"),
            ("one.value().id", "i64"),
            ("s.all.get_mut(&1).unwrap().id", "i64"),
            ("for user in s.all.iter() { see(user.id) }", "i64"),
        ],
    );
}

/// An `ArcSwap` lends out the `Arc` that it holds.
#[test]
fn an_arc_swap_gives_what_it_holds() {
    let start = "use arc_swap::{ArcSwap, ArcSwapAny, ArcSwapOption}; use std::sync::Arc;
        struct User { id: i64 } struct S {
            user: ArcSwap<User>, all: Arc<ArcSwap<Vec<User>>>, maybe: ArcSwapOption<User>,
            any: ArcSwapAny<Arc<User>>,
        }
        fn f(s: S) {";
    check(
        start,
        &[
            (
                "s.user.load()",
                "arc_swap::Guard<std::sync::Arc<crate::User>>",
            ),
            ("s.user.load().id", "i64"),
            ("s.user.load().clone()", "std::sync::Arc<crate::User>"),
            ("s.user.load_full()", "std::sync::Arc<crate::User>"),
            ("s.user.swap(x())", "std::sync::Arc<crate::User>"),
            ("s.any.load().id", "i64"),
            ("s.maybe.load_full()", "Option<std::sync::Arc<crate::User>>"),
            ("s.maybe.load().as_ref().unwrap().id", "i64"),
            (
                "if let Some(user) = &*s.maybe.load() { see(user.id) }",
                "i64",
            ),
            ("for user in s.all.load().iter() { see(user.id) }", "i64"),
            ("for user in s.all.load().as_ref() { see(user.id) }", "i64"),
            ("s.user.store(x())", "-"),
            (
                "ArcSwap::from_pointee(s.user.load_full())",
                "arc_swap::ArcSwap<std::sync::Arc<crate::User>>",
            ),
            (
                "ArcSwap::new(s.user.load_full())",
                "arc_swap::ArcSwap<crate::User>",
            ),
            ("ArcSwap::from(s.user.load_full()).load().id", "i64"),
            (
                "ArcSwapOption::from_pointee(User { id: 1 })",
                "arc_swap::ArcSwapOption<crate::User>",
            ),
            (
                "ArcSwapOption::from_pointee(Some(User { id: 1 }))",
                "arc_swap::ArcSwapOption<crate::User>",
            ),
            (
                "ArcSwapOption::new(s.maybe.load_full())",
                "arc_swap::ArcSwapOption<crate::User>",
            ),
            ("ArcSwapAny::new(s.user.load_full()).load().id", "i64"),
            ("ArcSwap::new(x())", "arc_swap::ArcSwap"),
        ],
    );
}

/// Nobody can clone the guard itself.
#[test]
fn a_clone_of_a_guard_is_one_of_what_is_in_it() {
    let start = "use std::{cell::RefCell, rc::Rc, sync::{Arc, Mutex, RwLock}};
        #[derive(Clone)] struct User { id: i64 } struct S {
            one: Mutex<User>, all: RwLock<User>, cell: Rc<RefCell<User>>, held: Mutex<Arc<User>>,
            fast: parking_lot::Mutex<User>, slow: tokio::sync::Mutex<User>,
        }
        async fn f(s: S) {";
    check(
        start,
        &[
            ("s.one.lock().unwrap().clone()", "crate::User"),
            ("s.all.read().unwrap().clone()", "crate::User"),
            ("s.cell.borrow().clone()", "crate::User"),
            (
                "s.cell.clone()",
                "std::rc::Rc<std::cell::RefCell<crate::User>>",
            ),
            ("s.fast.lock().clone()", "crate::User"),
            ("s.slow.lock().await.clone()", "crate::User"),
            (
                "s.held.lock().unwrap().clone()",
                "std::sync::Arc<crate::User>",
            ),
            (
                "let one = s.one.lock().unwrap(); see(one.clone())",
                "crate::User",
            ),
        ],
    );
}

/// The one of a pointer comes before the one of what is in it.
#[test]
fn as_ref_of_a_pointer_gives_what_is_in_it() {
    let start = "use std::sync::{Arc, Mutex}; struct User { id: i64 }
        impl AsRef<str> for User { fn as_ref(&self) -> &str { todo!() } }
        fn f(one: Arc<User>, maybe: Arc<Option<User>>, mut own: Box<User>, all: Arc<Vec<User>>,
             lock: Mutex<Option<User>>, plain: User) {";
    check(
        start,
        &[
            ("one.as_ref()", "crate::User"),
            ("own.as_mut().id", "i64"),
            ("maybe.as_ref()", "Option<crate::User>"),
            ("for user in all.as_ref() { see(user.id) }", "i64"),
            ("lock.lock().unwrap().as_ref()", "Option<crate::User>"),
            ("plain.as_ref()", "str"),
        ],
    );
}

/// What goes through containers, closures and patterns.
#[test]
fn the_error_of_a_result_has_a_type() {
    let start = "enum Bad { Read(String), Empty } struct User { id: i64 } struct Kind;
        impl Bad { fn kind(&self) -> Kind { Kind } }
        impl From<std::io::Error> for Bad { fn from(e: std::io::Error) -> Self { Bad::Empty } }
        impl TryFrom<u8> for User { type Error = Bad; fn try_from(id: u8) -> Result<Self, Bad> { todo!() } }
        fn load() -> Result<User, Bad> { todo!() } fn change(e: Bad) -> Kind { Kind }
        fn named(user: &User) -> String { todo!() }
        fn f(user: Option<User>, found: Result<User, String>, ids: Vec<u8>, names: Vec<String>) {";
    check(
        start,
        &[
            (
                "found.map_err(|e| Bad::Read(e))",
                "Result<crate::User, crate::Bad>",
            ),
            (
                "found.map_err(Bad::Read)",
                "Result<crate::User, crate::Bad>",
            ),
            (
                "found.map_err(Bad::from)",
                "Result<crate::User, crate::Bad>",
            ),
            ("found.map_err(|_| Bad::Empty)?.id", "i64"),
            ("load().map_err(change)", "Result<crate::User, crate::Kind>"),
            (
                "load().map_err(|e| e.kind())",
                "Result<crate::User, crate::Kind>",
            ),
            ("user.ok_or(Bad::Empty)", "Result<crate::User, crate::Bad>"),
            (
                "user.ok_or_else(|| Bad::Empty)",
                "Result<crate::User, crate::Bad>",
            ),
            // Something like `anyhow` or a `From` says what it is.
            ("load().context(\"a\")", "Result<crate::User, (error)>"),
            ("found.map_err(Into::into)", "Result<crate::User, (error)>"),
            ("found.map_err(|e| make(e))", "Result<crate::User, (error)>"),
            // Where the error comes out again.
            ("if let Err(e) = load() { see(e) }", "crate::Bad"),
            (
                "match load() { Ok(user) => 1, Err(e) => { see(e); 2 } }",
                "crate::Bad",
            ),
            (
                "if let Err(Bad::Read(text)) = load() { see(text) }",
                "String",
            ),
            ("load().unwrap_or_else(|e| see(e))", "crate::Bad"),
            ("load().map_err(|e| see(e))", "crate::Bad"),
            ("user.unwrap_or_else(|| see(user))", "Option<crate::User>"),
            ("load().map_err(Into::into).map_err(|e| see(e))", "-"),
            ("User::try_from(1).map_err(|e| see(e))", "crate::Bad"),
            // The `try_from` that each type has for itself has another one.
            ("User::try_from(found.unwrap()).map_err(|e| see(e))", "-"),
            // A function in the place of a closure.
            ("user.map(named)", "Option<String>"),
            ("ids.iter().map(ToString::to_string)", "Iterator<String>"),
            ("ids.iter().map(u64::from).max()", "Option<u64>"),
            ("names.iter().map(String::len).max()", "Option<usize>"),
            (
                "names.iter().map(|name| name.trim()).map(str::to_owned).next()",
                "Option<String>",
            ),
            (
                "names.iter().map(serde_json::to_string)",
                "Iterator<Result<String, serde_json::Error>>",
            ),
            ("ids.iter().map(unknown)", "-"),
        ],
    );
}

#[test]
fn the_value_fills_in_what_a_type_leaves_out() {
    let start = "use std::collections::HashMap;
        struct User { id: i64 } struct Kind; enum Bad { Empty }
        fn load() -> Result<User, Bad> { todo!() } fn users() -> Vec<User> { todo!() }
        fn f(ids: Vec<u8>, pairs: Vec<(u8, User)>, found: Vec<Result<User, Bad>>) {";
    check(
        start,
        &[
            (
                "let user: Result<_, Bad> = load(); user",
                "Result<crate::User, crate::Bad>",
            ),
            ("let user: Result<_, Bad> = load(); user?.id", "i64"),
            (
                "let Ok(user): Result<_, Bad> = load() else { return }; user.id",
                "i64",
            ),
            ("let user: _ = users().remove(0); user.id", "i64"),
            ("let all: Vec<_> = users(); all[0].id", "i64"),
            (
                "let all: Vec<_> = ids.iter().map(|&id| User { id }).collect(); all",
                "Vec<crate::User>",
            ),
            (
                "let all: Vec<_> = ids.iter().map(|&id| User { id }).collect(); all.first().unwrap().id",
                "i64",
            ),
            (
                "ids.iter().map(|&id| User { id }).collect::<Vec<_>>()",
                "Vec<crate::User>",
            ),
            (
                "ids.iter().map(|&id| User { id }).collect::<Vec<User>>()[0].id",
                "i64",
            ),
            (
                "ids.iter().map(|id| id.to_string()).collect::<String>()",
                "String",
            ),
            (
                "pairs.into_iter().collect::<HashMap<_, _>>()",
                "std::collections::HashMap<u8, crate::User>",
            ),
            (
                "let all: HashMap<_, _> = pairs.into_iter().collect(); all.get(&1).unwrap().id",
                "i64",
            ),
            (
                "found.into_iter().collect::<Result<Vec<_>, _>>()",
                "Result<Vec<crate::User>, crate::Bad>",
            ),
            (
                "found.into_iter().collect::<Result<Vec<_>, Kind>>()",
                "Result<Vec<crate::User>, crate::Kind>",
            ),
            (
                "found.into_iter().collect::<Result<Vec<_>, _>>()?[0].id",
                "i64",
            ),
            ("ids.iter().sum::<u8>()", "u8"),
            // Nobody knows what comes out here, and `_` is no type.
            ("let all: Vec<_> = make(); all", "Vec<unknown>"),
            ("let all: Vec<_> = make(); all[0]", "-"),
            (
                "let all: Vec<_> = make().collect(); all.first().unwrap()",
                "-",
            ),
            ("let one: _ = make(); one", "-"),
            ("let one: Option<_> = make(); one", "Option<unknown>"),
            // The type counts more than the value.
            ("let all: Box<dyn Load> = Box::new(Kind); all", "Box<Load>"),
        ],
    );
}

#[test]
fn a_trait_can_name_a_type() {
    let start = "struct User { id: i64 } struct Row { id: u8 } struct Users; struct Page<T>(Vec<T>);
        trait Table { type Row; fn first(&self) -> Self::Row; }
        impl Table for Users { type Row = Row; fn first(&self) -> Self::Row { todo!() } }
        impl Iterator for Users { type Item = User; fn next(&mut self) -> Option<Self::Item> { None } }
        impl<T> IntoIterator for Page<T> { type Item = T; }
        impl<T> Page<T> { fn first(&self) -> &T { todo!() } fn own(self) -> Self { self } }
        impl std::ops::Add<u8> for Users { type Output = User; fn add(self, by: u8) -> Self::Output { todo!() } }
        impl std::ops::Sub<u8> for Users { type Output = Row; fn sub(self, by: u8) -> Self::Output { todo!() } }
        struct Item; trait Make { fn make(&self) -> User; }
        fn f<T: Table, M: Make>(users: Users, page: Page<User>, t: T, m: M, all: &dyn Table, row: T::Row) {";
    check(
        start,
        &[
            ("users.first()", "crate::Row"),
            ("<Users as Table>::first(&users)", "crate::Table::Row"),
            ("users.next().unwrap().id", "i64"),
            ("for user in users { see(user.id) }", "i64"),
            ("for user in page { see(user.id) }", "i64"),
            ("users.map(|user| user.id).next()", "Option<i64>"),
            ("users.filter(|user| see(user.id)).count()", "i64"),
            ("page.first().id", "i64"),
            ("page.own().first().id", "i64"),
            // Each `impl` has an `Output` of its own.
            ("users.add(1).id", "i64"),
            ("users.sub(1).id", "u8"),
            // This one has nothing to do with the `Item` of an iterator.
            ("Item", "crate::Item"),
            // A trait does not say what these are, so they only have a name.
            ("t.first()", "crate::Table::Row"),
            ("all.first()", "crate::Table::Row"),
            ("row", "<T>::Row"),
            ("m.make().id", "i64"),
        ],
    );
    let project = project("trait Table { type Row; } fn f<T: Table>(row: T::Row) { row }");
    assert_eq!(project.type_of(wanted(&project)), None);
}

#[test]
fn self_has_a_type() {
    let cases = [
        ("impl User { fn f(&self) { self } }", "crate::User"),
        (
            "impl User { fn f(self: Arc<Self>) { self } }",
            "Arc<crate::User>",
        ),
        (
            "impl Page<u8> { fn f(self: Arc<Self>) { self } }",
            "Arc<crate::Page<u8>>",
        ),
        (
            "impl Page<u8> { fn f() -> Self { todo!() } fn g() { see(Self::f()) } }",
            "crate::Page<u8>",
        ),
        ("impl Load for User { fn f(&self) { self } }", "crate::User"),
        ("impl Load for [u8] { fn f(&self) { self } }", "(list)<u8>"),
        ("trait Load { fn f(&self) { self } }", "crate::Load"),
    ];
    for (code, wanted) in cases {
        let code = format!("struct User; struct Page<T>(T); {code}");
        let project = project(&code);
        let ty = project.outer_type_of(self::wanted(&project));
        assert_eq!(ty.as_ref().map_or("-".to_owned(), shown), wanted, "{code}");
    }
    // The input itself has one too, and so has the one of a closure.
    let project =
        project("struct User; impl User { fn f(&self, all: Vec<u8>) { all.iter().map(|id| 1) } }");
    let (file, source) = project.files().next().unwrap();
    let params = source
        .tree
        .nodes()
        .filter(|&id| matches!(source.tree.kind(id), Kind::Param { .. }));
    let types = params.map(|node| shown(&project.outer_type_of(Place { file, node }).unwrap()));
    assert_eq!(types.collect::<Vec<_>>(), ["crate::User", "Vec<u8>", "u8"]);
}

/// It is better to know nothing than something wrong.
#[test]
fn numbers_and_parts_of_lists_are_exact() {
    let start = "use std::{collections::{HashMap, HashSet, VecDeque}, num::NonZeroU32, ops::Range, time::Duration};
        struct Rope; impl std::ops::Index<Range<usize>> for Rope { type Output = str; fn index(&self, at: Range<usize>) -> &str { todo!() } }
        struct Meters(f32);
        fn f(n: u32, x: f32, wait: Duration, far: Meters, v: Vec<u8>, rope: Rope, i: usize, part: Range<usize>,
            queue: VecDeque<u8>, set: HashSet<u8>, map: HashMap<u8, String>, found: Result<u8, String>) {";
    check(
        start,
        &[
            ("n * 2", "u32"),
            ("2 * n", "u32"),
            ("n + n", "u32"),
            ("n * make()", "u32"),
            ("n * wait", "-"),
            ("x * far", "-"),
            ("2.0 * far", "-"),
            ("far * x", "-"),
            ("n.saturating_add(1)", "u32"),
            ("n.checked_mul(2)", "Option<u32>"),
            ("n.checked_mul(2)?", "u32"),
            ("b'a'", "u8"),
            ("'a'", "char"),
            ("NonZeroU32::new(1)", "Option<std::num::NonZeroU32>"),
            ("tokio::runtime::Runtime::new()?", "tokio::runtime::Runtime"),
            // One item or a part.
            ("v[i]", "u8"),
            ("v[1..2]", "(list)<u8>"),
            ("let part = 1..2; v[part]", "(list)<u8>"),
            ("let part = ..n; v.get(part)", "Option<(list)<u8>>"),
            ("v[part]", "(list)<u8>"),
            ("v.get(i)", "Option<u8>"),
            ("rope[1..2]", "str"),
            ("queue.remove(1)", "Option<u8>"),
            ("set.remove(&1)", "bool"),
            ("map.remove(&1)", "Option<String>"),
            ("map.retain(|key, value| see(key))", "u8"),
            ("map.retain(|key, value| see(value))", "String"),
            ("found.map(|id| id.to_string())", "Result<String, String>"),
            (
                "v.iter().find_map(|id| Some(id.to_string()))",
                "Option<String>",
            ),
            (
                "v.iter().flat_map(|id| vec![id.to_string()]).next()",
                "Option<String>",
            ),
            (
                "v.iter().filter_map(|id| Some(id.to_string())).next()",
                "Option<String>",
            ),
            // This one may not be there.
            ("let a = { #[cfg(unix)] n }; a", "-"),
        ],
    );
    // For data, `n * make()` is not sure to be a number.
    let project = project("fn f(n: u32) { n * make() }");
    assert_eq!(project.type_of(wanted(&project)), None);
}

#[test]
fn an_operator_gives_what_its_method_gives() {
    let start = "use std::ops::*; struct Money(i64); struct Total; struct Rate; struct Bag<T>(T); struct Made;
        impl Add for Money { type Output = Total; fn add(self, other: Money) -> Self::Output { todo!() } }
        impl Add<u8> for Money { type Output = Money; fn add(self, other: u8) -> Money { todo!() } }
        impl Sub for Money { type Output = Option<Money>; fn sub(self, other: Self) -> Option<Money> { todo!() } }
        impl Sub<&Money> for &Money { type Output = Option<Money>; fn sub(self, other: &Money) -> Option<Money> { todo!() } }
        impl Mul<Rate> for f32 { type Output = Rate; fn mul(self, other: Rate) -> Rate { todo!() } }
        impl Neg for Money { type Output = Self; fn neg(self) -> Self { todo!() } }
        impl Not for Money { type Output = bool; fn not(self) -> bool { true } }
        impl<T> Index<usize> for Bag<T> { type Output = T; fn index(&self, at: usize) -> &T { &self.0 } }
        impl<T> Deref for Bag<T> { type Target = T; fn deref(&self) -> &T { &self.0 } }
        make_operators!(Made);
        fn f(a: Money, b: Money, id: u8, x: f32, rate: Rate, bag: Bag<Money>, made: Made) {";
    check(
        start,
        &[
            ("a + b", "crate::Total"),
            ("a + id", "crate::Money"),
            ("(a + id).0", "i64"),
            ("(a + id) + b", "crate::Total"),
            // It is one of the two.
            ("a + make()", "-"),
            ("a - make()", "Option<crate::Money>"),
            ("a + 1", "crate::Money"),
            ("&a - &b", "Option<crate::Money>"),
            ("(a - b).unwrap().0", "i64"),
            ("x * rate", "crate::Rate"),
            ("x * 2.0", "f32"),
            ("x * make()", "f32"),
            ("-a", "crate::Money"),
            ("!a", "bool"),
            ("bag[1]", "crate::Money"),
            ("*bag", "crate::Money"),
            // This also compares, but `PartialEq` always gives a `bool`.
            ("a == b", "bool"),
            // Nobody sees what a macro makes.
            ("made + a", "-"),
            ("-made", "-"),
        ],
    );
}

#[test]
fn a_type_says_whether_it_is_borrowed() {
    let start = "use std::{collections::HashMap, sync::Arc};
        #[derive(Clone)] struct User { id: i64, name: String } struct Plain; #[bitflags] struct Bits;
        struct S<'a> { user: User, seen: &'a User, all: Vec<User> }
        type Shown<'a> = &'a User; type Own = User;
        impl User { fn new() -> User { todo!() } fn me(&self) -> &Self { self } fn copy(&self) -> Self { todo!() } }
        fn find<'a>(all: &'a [User]) -> Option<&'a mut User> { todo!() }
        fn f<T>(
            own: User, user: &User, long: &'static mut User, s: S, r: &S<'_>, shown: Shown, alias: Own, of: &Own,
            all: Vec<User>, seen: &Vec<User>, refs: Vec<&User>, some: Option<User>, map: HashMap<u8, User>,
            arc: Arc<User>, t: T, t2: &T, any: impl Load, one: &dyn Load, open: Box<dyn Load>, slice: &[User],
            plain: &Plain, bits: &Bits, twice: &'static &User, thrice: &mut &&User,
        ) {";
    let yes = [
        "user",
        "long",
        "&own",
        "&mut own",
        "shown",
        "of",
        "t2",
        "one",
        "slice",
        "\"a\"",
        "own.me()",
        "s.seen",
        "User::me(&own)",
        "find(slice).unwrap()",
        "all.first().unwrap()",
        "all.iter().next().unwrap()",
        "for user in &all { see(user) }",
        "for user in seen { see(user) }",
        "for user in refs { see(user) }",
        "for (id, user) in &map { see(user) }",
        "all.iter().map(|user| see(user))",
        "all.into_iter().filter(|user| see(user))",
        "all.sort_by_key(|user| see(user))",
        "map.get(&1).unwrap()",
        "map.values().next().unwrap()",
        "some.as_ref().unwrap()",
        "if let Some(user) = &some { see(user) }",
        "if let Some(ref user) = some { see(user) }",
        "let S { user, .. } = r; user",
        "let S { ref user, .. } = s; user",
        "let user = &own; user",
        "own.name.trim()",
        "own.name.as_str()",
        // It has no `Clone`, so this is one of the reference.
        "plain.clone()",
        // One `&` less, and there is still one.
        "*&&own",
        "*&user",
        "refs.first().copied().unwrap()",
        "refs.iter().map(|&user| see(user))",
        "for user in &refs { see(*user) }",
        "for &user in refs.iter() { see(user) }",
        "if let Some(user) = &Some(user) { see(*user) }",
        "twice.clone()",
        "*twice",
        "*thrice",
        "**thrice",
        "own.name.as_str().clone()",
        "&*own.name",
    ];
    let no = [
        "own",
        "alias",
        "all",
        "arc",
        "open",
        "*user",
        "User::new()",
        "User { id: 1, name: make() }",
        "own.copy()",
        "user.clone()",
        "bits.clone()",
        "Arc::clone(&arc)",
        "r.user",
        "s.all[0]",
        "for user in all { see(user) }",
        "for (id, user) in map { see(user) }",
        "all.into_iter().map(|user| see(user))",
        "all.pop().unwrap()",
        "all.first().cloned().unwrap()",
        "all.iter().map(|&user| see(user))",
        "map.remove(&1).unwrap()",
        "some.unwrap()",
        "if let Some(user) = some { see(user) }",
        "let S { user, .. } = s; user",
        "own.name.len()",
        "**&&own",
        "**twice",
        "***thrice",
        "refs.iter().map(|&&user| see(user))",
        "*own.name",
        "own.id + 1",
        "format!(\"{}\", 1)",
    ];
    // These can be a reference or not.
    let unknown = ["t", "any"];
    let expected = yes.map(|code| (code, Some(true))).into_iter();
    let expected = expected.chain(no.map(|code| (code, Some(false))));
    let expected = expected.chain(unknown.map(|code| (code, None)));
    let mut wrong = Vec::new();
    for (code, expected) in expected {
        let project = project(&format!("{start} {code} }}"));
        let ty = project.outer_type_of(wanted(&project));
        let found = ty.as_ref().map(Type::is_borrowed);
        if found != Some(expected) {
            wrong.push(format!("{code}: {found:?} and not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_type_knows_what_somebody_calls_it() {
    let start = "type Amount = i64; type Total = Amount; type Page<T> = Vec<T>;
        struct All; impl Iterator for All { type Item = Amount; fn next(&mut self) -> Option<Self::Item> { None } }
        fn f(id: i64, a: Amount, b: Total, c: Option<Amount>, d: Page<Amount>) {";
    for (code, expected) in [
        ("id", "i64"),
        ("a", "i64 = crate::Amount"),
        ("b", "i64 = crate::Amount = crate::Total"),
        ("c.unwrap()", "i64 = crate::Amount"),
        ("d", "Vec = crate::Page"),
        ("d[0]", "i64 = crate::Amount"),
        // Nobody calls it `All::Item`.
        ("All.next().unwrap()", "i64 = crate::Amount"),
    ] {
        let project = project(&format!("{start} {code} }}"));
        let ty = project.outer_type_of(wanted(&project));
        let names = ty.map_or("-".to_owned(), |ty| {
            ty.names().collect::<Vec<_>>().join(" = ")
        });
        assert_eq!(names, expected, "{code}");
    }
}

/// Everything can come out of a `*`, but nobody has a `Some` of their own.
#[test]
fn a_star_does_not_hide_the_usual_names() {
    let start = "use other::prelude::*; use more::*;
        fn f(id: u8, found: Option<u8>, all: Result<Vec<u8>, String>) {";
    check(
        start,
        &[
            ("Some(id)", "Option<u8>"),
            ("Err(id)", "Result<unknown, u8>"),
            ("None", "Option<unknown>"),
            ("if let Some(id) = found { see(id) }", "u8"),
            ("match all { Ok(all) => see(all), Err(e) => 1 }", "Vec<u8>"),
            ("match all { Ok(all) => 1, Err(e) => see(e) }", "String"),
            ("String::new()", "String"),
            ("Vec::<u8>::new()", "Vec<u8>"),
            ("Made(id)", "-"),
        ],
    );
}

/// These modules have none of the names that every file has.
#[test]
fn a_star_of_the_standard_library_does_not_hide_the_usual_names() {
    for star in ["std::io::prelude", "std::cmp::Ordering", "std::io"] {
        let start = format!("use {star}::*; fn f(size: f64, found: Option<u8>, text: String) {{");
        check(
            &start,
            &[
                ("size", "f64"),
                ("if let Some(id) = found { see(id) }", "u8"),
                ("text", "String"),
                ("Vec::<u8>::new()", "Vec<u8>"),
            ],
        );
    }
}

/// Your own `Vec` can give anything, whatever the usual one does.
#[test]
fn an_own_type_hides_the_usual_one() {
    check(
        "struct Vec<T>(T); struct Data<T>(T); struct Text; fn text(v: &Vec<u8>) -> &str { todo!() }
        impl<T> std::ops::Index<usize> for Vec<T> { fn index(&self, at: usize) -> &str { todo!() } }
        impl<T> Vec<T> { fn first(&self) -> &str { todo!() } }
        impl Text { fn len(&self) -> i64 { 1 } }
        fn f(v: Vec<u8>, data: Data<String>, text: Text) {",
        &[
            ("v", "crate::Vec<u8>"),
            ("v[0]", "str"),
            ("v[1..]", "-"),
            ("v.first()", "str"),
            ("v.len()", "-"),
            ("for x in v { see(x) }", "-"),
            ("data.len()", "-"),
            ("data.0", "String"),
            ("text.len()", "i64"),
            ("text.clone()", "crate::Text"),
            ("text.to_string()", "String"),
        ],
    );
}

/// Checks the type of each value in a function that starts with `start`.
fn check(start: &str, table: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for &(code, expected) in table {
        let ty = type_in(&format!("{start} {code} }}"));
        if ty != expected {
            wrong.push(format!("{code}: {ty} and not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A server often runs slow code on another thread, and then has two errors to look at.
#[test]
fn what_a_task_gives_has_a_type() {
    let start = "use tokio::{task::{self, spawn_blocking, JoinHandle}, time::timeout};
        use actix_web::web; use other::spawn;
        struct User { id: i64 } enum Bad { Gone }
        fn load() -> Result<User, Bad> { todo!() }
        async fn later() -> Result<User, Bad> { todo!() }
        async fn f(old: JoinHandle<User>, twice: Option<Option<u8>>, both: Result<Result<User, Bad>, other::Error>) {";
    let user = "Result<crate::User, crate::Bad>";
    let task = "Result<Result<crate::User, crate::Bad>, tokio::task::JoinError>";
    let slow = "Result<Result<crate::User, crate::Bad>, tokio::time::error::Elapsed>";
    let block = "Result<Result<crate::User, crate::Bad>, actix_web::error::BlockingError>";
    check(
        start,
        &[
            ("spawn_blocking(move || load()).await", task),
            ("spawn_blocking(load).await", task),
            ("task::spawn_blocking(|| { let a = 1; load() }).await", task),
            ("rocket::tokio::task::spawn_blocking(load).await", task),
            ("actix_web::rt::task::spawn_blocking(load).await", task),
            ("tokio::spawn(later()).await", task),
            ("task::spawn(async { load() }).await", task),
            ("let task = tokio::spawn(later()); task.await", task),
            ("old.await", "Result<crate::User, tokio::task::JoinError>"),
            ("timeout(wait, later()).await", slow),
            ("web::block(move || load()).await", block),
            ("spawn_blocking(load).await?", user),
            ("spawn_blocking(load).await.unwrap()?.id", "i64"),
            ("timeout(wait, later()).await??.id", "i64"),
            // The two in one.
            (
                "spawn_blocking(load).await.map_err(|_| Bad::Gone).flatten()",
                user,
            ),
            (
                "spawn_blocking(|| x()).await.map_err(|_| Bad::Gone).flatten()",
                "Result<unknown, crate::Bad>",
            ),
            ("both.flatten()", user),
            ("twice.flatten()", "Option<u8>"),
            // Nobody knows these.
            ("spawn_blocking(|| x()).await?", "-"),
            ("spawn(later()).await", "-"),
            ("other::task::spawn_blocking(load).await", "-"),
        ],
    );
}

#[test]
fn a_list_has_a_type() {
    let start = "struct User { id: i64 } type Key = [u8; 32];
        fn f(users: &[User], names: [String; 4], all: Vec<User>, key: &Key, text: String) {";
    check(
        start,
        &[
            // As somebody wrote it.
            ("users", "(list)<crate::User>"),
            ("names", "(list)<String>"),
            ("key", "(list)<u8>"),
            ("let all: Option<&mut [u8]>; all", "Option<(list)<u8>>"),
            ("let all: [[u8; 2]; 3]; all", "(list)<(list)<u8>>"),
            ("let all: [_; 3]; all", "(list)<unknown>"),
            ("vec![0_u8, // one; two\n 1]", "Vec<u8>"),
            ("vec![(0_u8, true); 3]", "Vec<(tuple)<u8, bool>>"),
            ("vec![[0_u8; 4]; 3]", "Vec<(list)<u8>>"),
            ("vec![[0_u8; 4]]", "Vec<(list)<u8>>"),
            ("vec![[[0_u8; 4]; 2]]", "Vec<(list)<(list)<u8>>>"),
            ("vec![ /* a */ 0_u8; 3]", "Vec<u8>"),
            // As a value.
            ("[1_u8, 2]", "(list)<u8>"),
            ("[1, 2, 3_i64]", "(list)<i64>"),
            ("[1, 2]", "(list)<unknown>"),
            ("[]", "(list)<unknown>"),
            ("&[text]", "(list)<String>"),
            ("[None; users.len()]", "(list)<Option<unknown>>"),
            ("vec![None; users.len()]", "Vec<Option<unknown>>"),
            ("[0_u8; 4]", "(list)<u8>"),
            ("(1_u8, 2_i64)", "(tuple)<u8, i64>"),
            // Bytes.
            ("b\"abc\"", "(list)<u8>"),
            ("br#\"abc\"#", "(list)<u8>"),
            ("b'a'", "u8"),
            ("'a'", "char"),
            ("c\"abc\"", "std::ffi::CStr"),
            ("\"abc\"", "str"),
            ("text.as_bytes()", "(list)<u8>"),
            ("text.into_bytes()", "Vec<u8>"),
            // What comes out of it.
            ("users[0]", "crate::User"),
            ("users[1..]", "(list)<crate::User>"),
            ("all[..2]", "(list)<crate::User>"),
            ("text[..2]", "str"),
            ("all.as_slice()", "(list)<crate::User>"),
            ("users.to_vec()", "Vec<crate::User>"),
            ("users.to_owned()", "Vec<crate::User>"),
            ("users.len()", "usize"),
            ("users.first().unwrap().id", "i64"),
            ("users.iter().map(|user| user.id).max()", "Option<i64>"),
            ("users.split_at(1).0", "(list)<crate::User>"),
            ("users.split_first().unwrap().1[0].id", "i64"),
            ("for user in users { see(user) }", "crate::User"),
            ("users.iter().map(|user| see(user))", "crate::User"),
        ],
    );
}

/// `select!` waits for the value of each branch.
#[test]
fn a_branch_of_select_has_waited() {
    let start = "use tokio::select; struct Db; struct Bad;
        async fn load() -> Db { Db } async fn may() -> Result<Db, Bad> { todo!() }
        async fn f(on: bool, jobs: Jobs) { let mut task = load();";
    check(
        start,
        &[
            ("tokio::select! { x = load() => { see(x); } }", "crate::Db"),
            (
                "select! { _ = stop() => {}, x = load() => see(x), else => {} }",
                "crate::Db",
            ),
            ("futures::select! { x = task => see(x), }", "crate::Db"),
            (
                "select! { biased; x = &mut task, if on => see(x) }",
                "crate::Db",
            ),
            ("select! { Ok(x) = may() => see(x) }", "crate::Db"),
            (
                "select! { x = may() => see(x) }",
                "Result<crate::Db, crate::Bad>",
            ),
            // Nobody waits in the code of a branch.
            (
                "select! { _ = stop() => { let x = load(); see(x) } }",
                "std::future::Future<crate::Db>",
            ),
            (
                "select! { _ = stop() => { if let x = load() { see(x) } } }",
                "std::future::Future<crate::Db>",
            ),
            (
                "if let x = load() { see(x) }",
                "std::future::Future<crate::Db>",
            ),
            ("select! { x = jobs.next() => see(x) }", "-"),
            // What comes out of it is the value of one of them.
            (
                "let y = tokio::select! { x = load() => x, _ = stop() => return }; see(y);",
                "crate::Db",
            ),
            (
                "let y = select! { _ = stop() => return, x = may(), if on => x? }; see(y);",
                "crate::Db",
            ),
            (
                "let y = select! { _ = stop() => None, x = load() => { Some(x) } }; see(y);",
                "Option<crate::Db>",
            ),
            (
                "let y = futures::select! { x = task => 1u8, complete => 2 }; see(y);",
                "u8",
            ),
            (
                "let y = select! { recv(jobs) -> _ => Db, default => return }; see(y);",
                "crate::Db",
            ),
            (
                "let y = select! { x = jobs.next() => x, _ = stop() => return }; see(y);",
                "-",
            ),
        ],
    );
}

/// `Default::default()` can give anything, so the code around it says what it is.
#[test]
fn a_trait_is_not_what_it_makes() {
    let start =
        "use std::str::FromStr; struct Conf; impl Conf { fn load() -> Option<Conf> { None } }
        fn f(on: bool, text: String) {";
    check(
        start,
        &[
            ("Default::default()", "-"),
            ("From::from(text)", "-"),
            ("std::convert::TryFrom::try_from(text)", "-"),
            ("FromStr::from_str(&text)", "-"),
            (
                "let c = match Conf::load() { None => Default::default(), Some(c) => c }; c",
                "crate::Conf",
            ),
            (
                "let c = if on { Default::default() } else { Conf }; c",
                "crate::Conf",
            ),
            ("let c: Conf = Default::default(); c", "crate::Conf"),
            // These are types.
            ("lib::Conf::default()", "lib::Conf"),
            ("lib::From::from(text)", "lib::From"),
            ("String::from(text)", "String"),
        ],
    );
}

#[test]
fn some_methods_of_libraries_give_another_type() {
    let start = "use std::path::Path; use serde_json::Value;
        fn f(json: Value, config: &toml::Value, own: lib::Value, name: Option<String>, list: Option<Vec<u8>>,
            bad: Result<String, Bad>, path: Option<std::path::PathBuf>, size: u64, letter: char) {";
    check(
        start,
        &[
            // This is not the `Path` of a web framework.
            ("Path::new(\"a\")", "std::path::Path"),
            (
                "Path::new(\"a\").strip_prefix(\"/a\").unwrap()",
                "std::path::Path",
            ),
            ("Path::new(\"a\").to_owned()", "std::path::PathBuf"),
            ("axum::extract::Path::new(size)", "axum::extract::Path<u64>"),
            // It is only a text if it is one.
            ("json.as_str()", "Option<str>"),
            ("json.get(\"a\")?.as_str().unwrap()", "str"),
            ("config.as_str()", "Option<str>"),
            ("config.as_integer()", "Option<i64>"),
            ("json.to_string()", "String"),
            ("own.as_str()", "str"),
            ("letter.to_uppercase()", "Iterator<char>"),
            ("letter.to_ascii_uppercase()", "char"),
            ("letter.to_string()", "String"),
            ("name.as_deref()", "Option<str>"),
            ("list.as_deref()", "Option<(list)<u8>>"),
            ("path.as_deref()", "Option<std::path::Path>"),
            ("bad.as_deref()", "Result<str, Bad>"),
            ("name.as_ref()", "Option<String>"),
            ("size.checked_ilog2()", "Option<u32>"),
            ("size.leading_zeros()", "u32"),
            ("size.checked_add(1)", "Option<u64>"),
        ],
    );
}

/// Taking a value out of something borrowed gives the value itself.
#[test]
fn what_is_taken_out_is_not_borrowed() {
    let start = "use std::mem; struct Tx;
        struct Jobs { all: Vec<Tx>, one: Option<Tx>, more: std::sync::Mutex<Vec<Tx>> }
        fn f(jobs: &mut Jobs, one: &mut Option<Tx>, all: &mut Vec<Tx>, text: &mut String) {";
    for (code, expected, is_borrowed) in [
        (
            "for tx in mem::take(&mut jobs.all) { see(tx); }",
            "crate::Tx",
            Some(false),
        ),
        (
            "let all = mem::take(&mut *jobs.more.lock().unwrap()); for tx in all { see(tx); }",
            "crate::Tx",
            Some(false),
        ),
        (
            "for tx in std::mem::take(all) { see(tx); }",
            "crate::Tx",
            Some(false),
        ),
        (
            "for tx in all.split_off(1) { see(tx); }",
            "crate::Tx",
            Some(false),
        ),
        ("for tx in all.iter() { see(tx); }", "crate::Tx", Some(true)),
        (
            "mem::replace(&mut jobs.one, None)",
            "Option<crate::Tx>",
            Some(false),
        ),
        (
            "if let Some(tx) = one.take() { see(tx); }",
            "crate::Tx",
            Some(false),
        ),
        (
            "if let Some(tx) = one.replace(Tx) { see(tx); }",
            "crate::Tx",
            Some(false),
        ),
        (
            "if let Some(tx) = one { see(tx); }",
            "crate::Tx",
            Some(true),
        ),
        ("text.split_off(3)", "String", Some(false)),
        (
            "clap::Command::new(\"x\").arg(\"a\")",
            "clap::Command",
            Some(false),
        ),
        (
            "std::process::Command::new(\"x\").arg(\"a\")",
            "std::process::Command",
            Some(true),
        ),
    ] {
        let project = project(&format!("{start} {code} }}"));
        let ty = project.outer_type_of(wanted(&project)).unwrap();
        let found = (shown(&ty), ty.is_borrowed());
        assert_eq!(found, (expected.to_owned(), is_borrowed), "{code}");
    }
    check(start, &[("lib::mem::take(all)", "-")]);
}

/// An own `State<T>` can be something else than the one of a web framework, which gives the `T`.
#[test]
fn an_own_wrapper_does_not_stand_for_what_is_in_it() {
    let targets = |start: &str, ty: &str| {
        let project = project(&format!("{start} struct Db; fn f(x: {ty}) {{ x }}"));
        let ty = project.outer_type_of(wanted(&project)).unwrap();
        let all = ty.with_target().map(|ty| ty.name.clone());
        all.collect::<Vec<_>>().join(" ")
    };
    let own = "struct State<T> { items: Vec<T> }";
    assert_eq!(targets(own, "State<Db>"), "crate::State");
    assert_eq!(
        targets(own, "std::sync::Arc<State<Db>>"),
        "std::sync::Arc crate::State"
    );
    let library = "use axum::extract::State;";
    assert_eq!(
        targets(library, "State<Db>"),
        "axum::extract::State crate::Db"
    );
}

/// The method in `impl Ext for Vec<u8>` says nothing about a `Vec<Db>`.
#[test]
fn a_method_for_other_items_gives_no_type() {
    let start = "struct Db; trait Ext { fn first(&self) -> Option<u8>; fn both(&self) -> u8; }
        impl Ext for Vec<u8> { fn first(&self) -> Option<u8> { None } fn both(&self) -> u8 { 1 } }
        impl Ext for Vec<String> { fn first(&self) -> Option<u8> { None } fn both(&self) -> u16 { 1 } }
        fn f(all: Vec<Db>, bytes: Vec<u8>, names: Vec<String>, some: Vec<lib::Alias>) {";
    check(
        start,
        &[
            ("all.first()", "Option<crate::Db>"),
            ("bytes.first()", "Option<u8>"),
            ("names.both()", "u16"),
            ("bytes.both()", "u8"),
            ("all.both()", "-"),
            // It can be another name for `u8`.
            ("some.both()", "-"),
        ],
    );
}

/// `as_deref` gives what the `Deref` of an own type leads to.
#[test]
fn as_deref_knows_an_own_deref() {
    let start = "use std::ops::Deref; struct A; struct Bad; struct Plain; struct D(A);
        impl Deref for D { type Target = A; fn deref(&self) -> &A { &self.0 } }
        struct Two(A); #[cfg(unix)] impl Deref for Two { type Target = A; }
        #[cfg(windows)] impl Deref for Two { type Target = Bad; }
        fn f(own: Option<D>, fails: Result<D, Bad>, two: Option<Two>, other: Option<lib::Guard>,
            conn: Option<&mut lib::Conn>, behind: Option<&D>, all: Option<&Vec<u8>>) {";
    check(
        start,
        &[
            ("own.as_deref()", "Option<crate::A>"),
            ("own.as_deref_mut().unwrap()", "crate::A"),
            ("fails.as_deref()", "Result<crate::A, crate::Bad>"),
            // Nobody can tell, so its methods still have the name of the type itself.
            ("two.as_deref()", "Option<crate::Two>"),
            ("other.as_deref()", "Option<lib::Guard>"),
            // This only looks behind the `&`.
            ("conn.as_deref_mut()", "Option<lib::Conn>"),
            ("behind.as_deref()", "Option<crate::D>"),
            ("all.as_deref()", "Option<Vec<u8>>"),
        ],
    );
}

/// The code around a number says what it is, and the methods of a number are well known.
#[test]
fn numbers_have_types() {
    let start = "use std::cmp; struct Money(u32); struct Num;
        impl Mul<f64> for Money { type Output = Money; fn mul(self, by: f64) -> Money { self } }
        impl Num { fn round(&self) -> Money { Money(1) } fn pow(&self, n: u32) -> Money { Money(1) } }
        mod own { pub fn min(a: u64, b: u64) -> super::Money { super::Money(1) } }
        fn f(a: f64, b: f32, n: u64, i: i16, at: &usize, money: Money, own: Num, x: X) {";
    check(
        start,
        &[
            ("let half = 0.5; half", "f64"),
            ("let many = 1e3; many", "f64"),
            ("let less = -0.5; less", "f64"),
            ("let half: f32 = 0.5; half", "f32"),
            ("a == see(0.5)", "-"),
            ("0.5 * b", "f32"),
            ("b * 0.5", "f32"),
            ("-0.5 * a", "f64"),
            ("let half = 0.5; half * b", "f32"),
            ("let half = 0.5; b * half", "f32"),
            ("let sum = 0.1 + 0.2; sum", "f64"),
            ("let sum = 1 + 0.2 * 3.0 - 1e3; sum", "f64"),
            ("let sum = -(0.1 + 0.2); sum", "f64"),
            ("let sum = (0.1 + 0.2) / (3.0 - 1.0); sum", "f64"),
            ("let mut sum = 0.1 + 0.2; sum", "f64"),
            ("let sum: f32 = 0.1 + 0.2; sum", "f32"),
            ("let sum = 0.1 + 0.2_f32; sum", "f32"),
            ("let sum = 0.1 + 0.2; sum * b", "f32"),
            ("(0.1 + 0.2) * b", "f32"),
            ("b * (0.1 + 0.2)", "f32"),
            ("0.1 + 0.2 + b", "f32"),
            ("n * (60 * 60)", "u64"),
            ("60 * 60 * n", "u64"),
            ("1 + n", "u64"),
            (
                "n + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1",
                "u64",
            ),
            (
                "money * 0.5 * 0.5 * 0.5 * 0.5 * 0.5 * 0.5 * 0.5 * 0.5 * 0.5 * 0.5",
                "crate::Money",
            ),
            // Nobody says what these are.
            ("let n = 1; n", "-"),
            ("let n = 1 + 2; n", "-"),
            ("let n = (1 + 2) * (3 + 4); n", "-"),
            ("set(0.1 + 0.2)", "-"),
            ("(0.1 + 0.2) * x", "-"),
            ("0.5 * x", "-"),
            ("1 << n", "-"),
            ("let n = 0x1f64; n", "-"),
            ("let n = 0x1e3; n", "-"),
            // Methods.
            ("a.round()", "f64"),
            ("b.sqrt()", "f32"),
            ("f64::round(a)", "f64"),
            ("10_f64.powi(3)", "f64"),
            ("a.to_bits()", "u64"),
            ("let half = 0.5; half.to_bits()", "-"),
            ("a.sin_cos().1", "f64"),
            ("a.is_nan()", "bool"),
            ("n.pow(2)", "u64"),
            ("i.abs()", "i16"),
            ("i.unsigned_abs()", "u16"),
            ("n.leading_zeros()", "u32"),
            ("n.checked_add(1)", "Option<u64>"),
            ("n.overflowing_add(1).1", "bool"),
            ("n.to_le_bytes()", "(list)<u8>"),
            ("u32::from_le_bytes(x)", "u32"),
            ("u32::max(1, 2)", "u32"),
            ("cmp::min(n, 5)", "u64"),
            ("std::cmp::max(5, n)", "u64"),
            ("cmp::max(make(), n)", "u64"),
            // Not a method of this kind of number.
            ("n.round()", "-"),
            ("a.pow(2)", "-"),
            // These are yours.
            ("own.round()", "crate::Money"),
            ("own.pow(2)", "crate::Money"),
            ("own::min(n, n)", "crate::Money"),
            ("cmp::min(1, 2)", "-"),
            ("x.round()", "-"),
            ("lib::cmp::min(n, n)", "-"),
        ],
    );
    let of_literal = |code: &str| {
        let project = project(&format!("fn f(a: f64, b: f32, n: u64, x: X) {{ {code}; }}"));
        let (file, source) = project.files().next().unwrap();
        let mut all = source.tree.nodes();
        let is_it = |&id: &NodeId| matches!(source.tree.kind(id), Kind::Literal(_));
        let node = all.find(is_it).unwrap();
        let ty = project.outer_type_of(Place { file, node });
        ty.map_or("-".to_owned(), |ty| shown(&ty))
    };
    for (code, expected) in [
        ("a == 0.5", "f64"),
        // Nothing else can say more about these.
        ("0.5 == 0.25", "f64"),
        ("0.5 + 1.0 == b", "f32"),
        ("let y = 0.5 + 1.0", "f64"),
        ("let y: f32 = 1.0 + 0.5", "f32"),
        ("1 + 2 == n", "u64"),
        ("b < 0.5", "f32"),
        ("0.5 + a", "f64"),
        ("-0.5 + b", "f32"),
        ("n > 1000", "u64"),
        ("let y = 0.5", "f64"),
        ("let y: f32 = 0.5", "f32"),
        ("let y: u8 = 5", "u8"),
        ("0.5 as u8", "f64"),
        // These could be an `f32`.
        ("x == 0.5", "-"),
        ("set(0.5)", "-"),
        ("vec![0.5]", "-"),
        ("if n == n { 0.5 } else { b }", "-"),
        ("n << 2", "-"),
        ("let y = 5", "-"),
    ] {
        assert_eq!(of_literal(code), expected, "{code}");
    }
}

/// What `std::fmt` gives has methods with everyday names, such as `finish`.
#[test]
fn what_formats_has_types() {
    let start =
        "use std::fmt::{self, Formatter}; struct Own; impl Own { fn field(&self) -> u8 { 1 } }
        fn f(f: &mut fmt::Formatter<'_>, g: &mut Formatter, own: Own, other: lib::Formatter) {";
    check(
        start,
        &[
            ("f.debug_struct(\"X\")", "std::fmt::DebugStruct"),
            ("g.debug_list().entry(1).entry(2)", "std::fmt::DebugList"),
            (
                "let mut f = f.debug_tuple(\"X\"); f.field(1); f.finish()",
                "Result<(tuple), std::fmt::Error>",
            ),
            ("f.write_str(\"x\")", "Result<(tuple), std::fmt::Error>"),
            ("f.alternate()", "bool"),
            ("f.width()", "Option<usize>"),
            ("own.field()", "u8"),
            ("other.debug_struct(\"X\")", "-"),
        ],
    );
}

/// `Read`, `Write`, `BufRead` and `Seek`, for what has them.
#[test]
fn reading_and_writing_have_types() {
    let start =
        "use std::{fs::File, io::{self, BufReader, Cursor, Read}, net::TcpStream}; struct Db;
        trait Load { fn read(&self) -> Db; fn seek(&self) -> Db; } mod own { pub struct File; }
        impl own::File { pub fn read(&self) -> Db { Db } }
        async fn f<R: Read, B: io::BufRead, L: Load, S: tokio::io::AsyncReadExt, O: lib::Read>(
            mut r: R, mut lines: B, mut file: File, net: &mut TcpStream, some: &mut impl Read,
            any: Box<dyn io::Write>, all: Cursor<Vec<u8>>, mut buffered: BufReader<File>,
            load: L, own: own::File, other: lib::File, more: O, mut later: S,
            mut soon: tokio::fs::File, buf: &mut [u8], lock: std::sync::RwLock<Db>,
        ) -> io::Result<()> {";
    check(
        start,
        &[
            ("r.read(buf)?", "usize"),
            ("some.read(buf)?", "usize"),
            ("file.read(buf)?", "usize"),
            ("let n = net.read(buf).unwrap(); n", "usize"),
            ("all.read(buf)?", "usize"),
            ("buffered.read_to_end(buf)?", "usize"),
            ("any.write(buf)?", "usize"),
            ("any.write_all(buf)?", "(tuple)"),
            ("file.seek(x)?", "u64"),
            ("file.metadata()?.len()", "u64"),
            ("r.take(5)", "std::io::Take<<R>>"),
            ("file.take(5).limit()", "u64"),
            ("file.take(5).into_inner()", "std::fs::File"),
            ("io::repeat(0).take(5).read(buf)?", "usize"),
            ("lines.read_line(x)?", "usize"),
            ("lines.lines().next().unwrap()?", "String"),
            ("io::stdin().lock().read_line(x)?", "usize"),
            ("soon.read(buf).await?", "usize"),
            ("soon.read_exact(buf).await?", "usize"),
            ("later.read(buf).await?", "usize"),
            (
                "soon.read(buf)",
                "std::future::Future<Result<usize, std::io::Error>>",
            ),
            // These are something else.
            ("load.read()", "crate::Db"),
            ("load.seek()", "crate::Db"),
            ("own.read()", "crate::Db"),
            ("own.seek(x)", "-"),
            ("other.read(buf)?", "-"),
            ("more.read(buf)?", "-"),
            (
                "lock.read().unwrap()",
                "std::sync::RwLockReadGuard<crate::Db>",
            ),
            ("vec![1_u8].iter().take(5)", "Iterator<u8>"),
        ],
    );
    let start = "use std::fs; mod own { pub mod fs { pub fn read(x: u8) -> u8 { x } } } fn f() {";
    check(
        start,
        &[
            ("fs::read(\"a\")", "Result<Vec<u8>, std::io::Error>"),
            ("fs::read_to_string(\"a\").unwrap()", "String"),
            (
                "tokio::fs::write(\"a\", x).await",
                "Result<(tuple), std::io::Error>",
            ),
            ("own::fs::read(1)", "u8"),
            ("other::fs::read(1)", "-"),
        ],
    );
    let start = "use std::io::prelude::*; struct Db; trait Load { fn read(&self) -> Db; }
        fn f<R: Read, L: Load>(mut r: R, some: &mut impl BufRead, load: L) -> std::io::Result<()> {";
    check(
        start,
        &[
            ("r.read(buf)?", "usize"),
            ("some.read_line(x)?", "usize"),
            ("load.read()", "crate::Db"),
        ],
    );
}

/// `byteorder`, `bytes` and `tokio` read numbers from anything with bytes in it.
#[test]
fn a_number_that_a_library_reads_has_a_type() {
    let error = "std::io::Error";
    let now = |ty: &str| format!("Result<{ty}, {error}>");
    let later = |ty: &str| format!("std::future::Future<Result<{ty}, {error}>>");
    let own = "struct Own; impl Own { fn read_u32(&mut self) -> u8 { 1 } fn get_u32(&mut self) -> u8 { 1 }
        fn remaining(&self) -> u8 { 1 } } struct Page(Vec<u8>); impl Read for Page {}";
    let start = format!(
        "use byteorder::{{ReadBytesExt, WriteBytesExt, LittleEndian}}; use std::{{fs::File, io::{{Cursor, Read}}}}; {own}
        fn f<R: Read, E: byteorder::ByteOrder>(r: &mut R, i: impl Read, file: File, c: Cursor<Vec<u8>>, b: &[u8], o: Own, p: Page) {{"
    );
    let result = [
        ("r.read_u32::<LittleEndian>()", now("u32")),
        ("r.read_u24::<byteorder::BE>()", now("u32")),
        ("r.read_uint::<E>(5)", now("u64")),
        ("i.read_i16::<E>()", now("i16")),
        ("file.read_f64::<LittleEndian>()", now("f64")),
        ("c.read_u8()", now("u8")),
        ("b.read_i48::<LittleEndian>()", now("i64")),
        ("p.read_u32::<LittleEndian>()", now("u32")),
        ("x.read_u32::<LittleEndian>()", now("u32")),
        ("r.read_u32::<LittleEndian>()?", "u32".to_owned()),
        ("file.write_u32::<LittleEndian>(1)", now("(tuple)")),
        ("LittleEndian::read_u32(b)", "u32".to_owned()),
        ("byteorder::BigEndian::read_uint(b, 3)", "u64".to_owned()),
        ("E::read_u16(b)", "u16".to_owned()),
        ("ReadBytesExt::read_u8(&mut file)", now("u8")),
        ("o.read_u32()", "u8".to_owned()),
        // The type is missing, or this can be of anybody.
        ("r.read_u32()", "-".to_owned()),
        ("x.read_u8()", "-".to_owned()),
        ("r.read_name::<LittleEndian>()", "-".to_owned()),
        ("b.get_u32()", "-".to_owned()),
    ];
    let checked = |start: &str, table: &[(&str, String)]| {
        let table = table.iter().map(|(code, ty)| (*code, ty.as_str()));
        check(start, &table.collect::<Vec<_>>());
    };
    checked(&start, &result);
    let start = format!(
        "use tokio::{{io::{{AsyncReadExt, AsyncWriteExt, AsyncRead, BufReader}}, net::TcpStream}}; {own}
        async fn f<R: AsyncRead + Unpin>(r: &mut R, s: TcpStream, b: BufReader<TcpStream>, o: Own, p: Page) {{"
    );
    let result = [
        ("s.read_u32()", later("u32")),
        ("s.read_u32().await?", "u32".to_owned()),
        ("s.read_u64_le().await.unwrap()", "u64".to_owned()),
        ("r.read_i128().await?", "i128".to_owned()),
        ("b.read_u8().await?", "u8".to_owned()),
        ("p.read_f32().await?", "f32".to_owned()),
        ("s.write_u16(5)", later("(tuple)")),
        ("AsyncReadExt::read_u16(&mut s).await?", "u16".to_owned()),
        ("o.read_u32()", "u8".to_owned()),
        ("s.read_u24()", "-".to_owned()),
        ("s.read_u32_be()", "-".to_owned()),
        ("x.read_u32()", "-".to_owned()),
    ];
    checked(&start, &result);
    let start = format!(
        "use bytes::{{Buf, BufMut, Bytes, BytesMut}}; {own}
        fn f<B: Buf>(b: B, i: &mut impl Buf, data: Bytes, all: BytesMut, list: &[u8], o: Own) {{"
    );
    let result = [
        ("data.get_u32()", "u32".to_owned()),
        ("all.get_i64_le()", "i64".to_owned()),
        ("b.get_u16_ne()", "u16".to_owned()),
        ("i.get_uint(3)", "u64".to_owned()),
        ("list.get_f32()", "f32".to_owned()),
        (
            "data.try_get_u32()",
            "Result<u32, bytes::TryGetError>".to_owned(),
        ),
        ("data.try_get_u32()?", "u32".to_owned()),
        ("b.remaining()", "usize".to_owned()),
        ("i.has_remaining()", "bool".to_owned()),
        ("all.len()", "usize".to_owned()),
        ("b.copy_to_bytes(4)", "bytes::Bytes".to_owned()),
        ("all.split_to(4)", "bytes::BytesMut".to_owned()),
        ("all.split_to(4).freeze()", "bytes::Bytes".to_owned()),
        ("all.put_u32(4)", "(tuple)".to_owned()),
        ("Buf::get_u8(&mut data)", "u8".to_owned()),
        ("o.get_u32()", "u8".to_owned()),
        ("o.remaining()", "u8".to_owned()),
        ("x.get_u32()", "-".to_owned()),
        ("x.remaining()", "-".to_owned()),
        ("data.get_u24()", "-".to_owned()),
    ];
    checked(&start, &result);
    // The trait can come in another way, and then it is still there.
    for (code, expected) in [
        (
            "use byteorder::*; fn f(r: &[u8]) { r.read_u8() }",
            "Result<u8, std::io::Error>",
        ),
        (
            "use tokio::io::*; fn f(r: &[u8]) { r.read_u8() }",
            "std::future::Future<Result<u8, std::io::Error>>",
        ),
        (
            "use bytes::Buf as _; fn f(r: axum::body::Bytes) { r.get_u8() }",
            "u8",
        ),
        ("fn f(r: impl bytes::Buf) { r.get_u8() }", "u8"),
        ("fn f(r: &mut dyn bytes::Buf) { r.get_u8() }", "u8"),
        (
            "mod a { pub use bytes::Buf; } use a::Buf; fn f(r: &[u8]) { r.get_u8() }",
            "u8",
        ),
        (
            "mod a { pub use bytes::*; } use a::*; fn f(r: &[u8]) { r.get_u8() }",
            "u8",
        ),
        // Both have this one, and the type tells them apart.
        (
            "use byteorder::ReadBytesExt; use tokio::io::AsyncReadExt; fn f(r: tokio::net::TcpStream) { r.read_u8() }",
            "std::future::Future<Result<u8, std::io::Error>>",
        ),
        (
            "use byteorder::ReadBytesExt; use tokio::io::AsyncReadExt; fn f(r: &[u8]) { r.read_u8() }",
            "Result<u8, std::io::Error>",
        ),
        (
            "use byteorder::ReadBytesExt; use tokio::io::AsyncReadExt; fn f(r: lib::Any) { r.read_u8() }",
            "-",
        ),
        // An own trait, and one that nobody imports.
        (
            "trait Buf { fn get_u8(&mut self) -> char; } fn f(r: impl Buf) { r.get_u8() }",
            "char",
        ),
        ("trait Buf {} fn f(r: impl Buf) { r.get_u8() }", "-"),
        ("use bytes::Bytes; fn f(r: lib::Row) { r.get_u8() }", "-"),
        (
            "use crate::own::Buf; mod own { pub trait Buf {} } fn f(r: lib::Row) { r.get_u8() }",
            "-",
        ),
        // A method of somebody else, in a file that also has the trait.
        ("use bytes::Buf; fn f(r: config::Config) { r.get_int(KEY) }", "-"),
        ("use bytes::Buf; fn f(r: lib::Row) { r.get_u32(KEY) }", "-"),
        ("use bytes::Buf; fn f(r: lib::Row) { r.get_u32() }", "u32"),
        (
            "use bytes::Buf; fn f(r: std::collections::HashMap<u8, u8>) { r.get_int(3) }",
            "-",
        ),
        (
            "use bytes::Buf; fn f(r: std::io::Cursor<Vec<u8>>) { r.get_int(3) }",
            "i64",
        ),
        ("use bytes::Buf; fn f(r: &[u8]) { r.get_uint_le(3) }", "u64"),
        ("use bytes::Buf; fn f(r: &[u8]) { r.get_uint_le() }", "-"),
        (
            "use tokio::io::AsyncReadExt; fn f(r: std::fs::File) { r.read_u32() }",
            "-",
        ),
        (
            "use tokio::io::AsyncReadExt; fn f(r: Box<std::fs::File>) { r.read_u32() }",
            "-",
        ),
        (
            "use tokio::io::AsyncReadExt; fn f(r: tokio::fs::File) { r.read_u32() }",
            "std::future::Future<Result<u32, std::io::Error>>",
        ),
        // Nobody knows if it is this one.
        (
            "use tokio::io::AsyncReadExt; fn f(r: tokio::fs::File) { r.read_u32() }
                trait Ext { fn read_u32(&mut self) -> char; } impl<T> Ext for T { fn read_u32(&mut self) -> char { 'a' } }",
            "-",
        ),
    ] {
        assert_eq!(type_in(code), expected, "{code}");
    }
}

#[test]
fn a_program_has_a_type() {
    let start = "use std::process::{Child, Command}; struct Db; mod own { pub struct Command; }
        impl own::Command { pub fn new(x: u8) -> Self { x } pub fn spawn(&self) -> Db { Db } }
        async fn f(mut child: Child, own: own::Command, other: lib::Command) -> std::io::Result<()> {";
    check(
        start,
        &[
            ("Command::new(\"a\").spawn()?", "std::process::Child"),
            (
                "let c = Command::new(\"a\").arg(1).spawn().unwrap(); c",
                "std::process::Child",
            ),
            ("Command::new(\"a\").output()?.stdout", "Vec<u8>"),
            ("Command::new(\"a\").status()?.success()", "bool"),
            ("child.wait()?.code()", "Option<i32>"),
            ("child.try_wait()?", "Option<std::process::ExitStatus>"),
            ("child.id()", "u32"),
            ("child.stdin.take().unwrap()", "std::process::ChildStdin"),
            ("child.stdin.take().unwrap().write(x)?", "usize"),
            (
                "tokio::process::Command::new(\"a\").spawn()?",
                "tokio::process::Child",
            ),
            (
                "tokio::process::Command::new(\"a\").output().await?",
                "std::process::Output",
            ),
            (
                "tokio::process::Command::new(\"a\").spawn()?.id()",
                "Option<u32>",
            ),
            ("own.spawn()", "crate::Db"),
            ("own::Command::new(1).spawn()", "crate::Db"),
            ("other.spawn()?", "-"),
        ],
    );
}

#[test]
fn a_pointer_has_a_type() {
    let start = "struct Db; impl Db { fn add(&self) -> u8 { 1 } }
        fn f(n: &u8, db: &mut Db, at: *mut Db, x: X) {";
    check(
        start,
        &[
            ("n as *const u8", "(pointer)<u8>"),
            ("db as *mut Db", "(pointer)<crate::Db>"),
            ("at", "(pointer)<crate::Db>"),
            ("*at", "crate::Db"),
            ("(*at).add()", "u8"),
            ("at.add(1)", "(pointer)<crate::Db>"),
            ("at.is_null()", "bool"),
            ("n as *const u8 as usize", "usize"),
            ("x as *const _", "(pointer)<unknown>"),
        ],
    );
}

/// The type of `text.parse()` is what the code around it asks for.
#[test]
fn what_is_made_for_the_code_around_it_has_a_type() {
    let start = "use regex::Regex; struct Page { search: Regex } fn find(search: Regex) {}
        fn unknown() -> Result<(), E> {";
    let regex = "Result<regex::Regex>";
    for (body, expected) in [
        ("let search = text.parse::<Regex>()?;", regex),
        ("let search: Regex = text.parse()?;", regex),
        ("let search: Regex = text.parse().unwrap();", regex),
        ("let search: Result<Regex, E> = text.parse();", regex),
        ("find(text.parse()?);", regex),
        ("Page { search: text.parse()? };", regex),
        ("let search: Regex = text.try_into()?;", regex),
        ("let search: Regex = text.into();", "regex::Regex"),
        (
            "let search: Regex = Some(text).map(|text| text.into())?;",
            "-",
        ),
        ("let search = text.parse()?;", "-"),
        ("let search = text.into();", "-"),
        ("let search: _ = text.into();", "-"),
    ] {
        let project = project(&format!("{start} {body} }}"));
        let file = project.files().next().unwrap().0;
        let tree = &project.file(file).tree;
        let is_made = |&node: &NodeId| match tree.kind(node) {
            Kind::MethodCall { method, .. } => {
                matches!(tree.text(*method), "into" | "parse" | "try_into")
            }
            _ => false,
        };
        let node = tree.nodes().find(is_made).unwrap();
        let ty = project.outer_type_of(Place { file, node });
        let ty = ty.map_or("-".to_owned(), |ty| shown(&ty));
        assert_eq!(ty, expected, "{body}");
    }
}

/// The compiler takes the one that the function asks for, so nobody has to write it down.
#[test]
fn into_of_an_input_gives_what_the_function_asks_for() {
    let id = "crate::Id";
    for (function, expected) in [
        ("fn f(x: impl Into<Id>) { see(x.into()); }", id),
        ("fn f(x: impl Into<Id> + Copy) { see(x.into()); }", id),
        ("fn f<T: Into<Id>>(x: T) { see(x.into()); }", id),
        (
            "fn f<T>(x: T) where T: Copy + Into<Id> { see(x.into()); }",
            id,
        ),
        (
            "fn f(x: impl TryInto<Id>) { see(x.try_into().unwrap()); }",
            id,
        ),
        (
            "fn f(x: impl Into<Id>) { let y: u8 = x.into(); see(y); }",
            "u8",
        ),
        // It does not matter which trait comes first.
        ("fn f(x: impl Copy + Into<Id>) { see(x.into()); }", id),
        (
            "fn f(x: impl Send + Copy + Into<Id>) { see(x.into()); }",
            id,
        ),
        ("fn f(x: impl Named + Into<Id>) { see(x.into()); }", id),
        ("fn f(x: impl Into<Id> + Named) { see(x.into()); }", id),
        (
            "fn f(x: impl Copy + Into<Id>) { let y = x; see(y.into()); }",
            id,
        ),
        // An own trait can ask for it too.
        ("fn f(x: impl Turns) { see(x.into()); }", id),
        ("fn f<T: Turns>(x: T) { see(x.into()); }", id),
        ("fn f<T: Turns + Into<Id>>(x: T) { see(x.into()); }", id),
        ("fn f<T: Turns + Into<u8>>(x: T) { see(x.into()); }", "-"),
        ("fn f<T: TurnsInto<Id>>(x: T) { see(x.into()); }", "-"),
        ("fn f<T: Into<Id> + Into<u8>>(x: T) { see(x.into()); }", "-"),
        ("fn f<T: Copy>(x: T) { see(x.into()); }", "-"),
        ("fn f<T: TryInto<Id>>(x: T) { see(x.into()); }", "-"),
        ("fn f(x: Id) { see(x.into()); }", "-"),
        // It asks nothing of the reference.
        ("fn f<T: Into<Id>>(x: T) { see((&x).into()); }", "-"),
    ] {
        let code = format!(
            "pub struct Id; trait Named {{}} trait Turns: Into<Id> {{}} trait TurnsInto<T>: Into<T> {{}}
            fn see<T>(x: T) {{}} {function}"
        );
        assert_eq!(type_in(&code), expected, "{function}");
    }
}

/// Each answer is kept for the next one who asks. It must not depend on what somebody asked
/// before, also not if a type needs itself, or if a chain is too long for one search.
#[test]
fn a_type_does_not_depend_on_who_asks_first() {
    let chain: String = (1..400)
        .map(|number| format!("let a{number} = a{}.same();", number - 1))
        .collect();
    let code = format!(
        "pub struct Money(u8); pub struct Id; impl From<Id> for Money {{ fn from(id: Id) -> Self {{ Money(1) }} }}
        impl From<Money> for Id {{ fn from(money: Money) -> Self {{ Id }} }}
        impl Money {{ fn same(self) -> Self {{ self }} fn id(self) -> Id {{ Id::from(self) }} }}
        pub trait Next {{ type Item; fn next(&self) -> Self::Item; }}
        impl Next for Money {{ type Item = <Id as Next>::Item; fn next(&self) -> Self::Item {{ Id.next() }} }}
        impl Next for Id {{ type Item = <Money as Next>::Item; fn next(&self) -> Self::Item {{ Money(1).next() }} }}
        type Left = Right; type Right = Left; struct Loop {{ left: Left, right: Right }}
        macro_rules! again {{ ($x:expr) => {{ again!($x) }} }}
        fn f(a0: Money, own: Loop, list: Vec<Money>) {{
            {chain}
            let mut x = loop {{ let y = x; x = y; break x; }};
            let z = if a {{ z }} else {{ a399 }}; let w = again!(w);
            let one = Id::from(Money::from(Id::from(list[0].same()))); let left = own.left.right;
            let two = list.iter().map(|money| money.id()).map(|id| Money::from(id)).next();
            two.unwrap().next();
        }}"
    );
    let new = || {
        let file = ("src/lib.rs".to_owned(), zeroday_rust::read(code.clone()));
        Project::new(vec![file], Vec::new(), zeroday_libraries::known())
    };
    let one = new();
    let (file, tree) = one
        .files()
        .map(|(id, file)| (id, &file.tree))
        .next()
        .unwrap();
    let all: Vec<Place> = tree.nodes().map(|node| Place { file, node }).collect();
    let ask = |project: &Project, at: &Place| (*at, project.outer_type_of(*at));
    let forwards: Vec<_> = all.iter().map(|at| ask(&one, at)).collect();
    let other = new();
    let mut backwards: Vec<_> = all.iter().rev().map(|at| ask(&other, at)).collect();
    backwards.reverse();
    assert_eq!(forwards, backwards);
    // Again, now that everything is known.
    let again: Vec<_> = all.iter().map(|at| ask(&one, at)).collect();
    assert_eq!(forwards, again);
    let count = forwards.iter().filter(|(_, ty)| ty.is_some()).count();
    assert!(count > 100, "{count}");
    // Alone, with nobody who asked before. Not for each one, as that takes long.
    for (at, known) in forwards.iter().step_by(997) {
        assert_eq!(new().outer_type_of(*at), *known);
    }
}

/// The trait only says `Self`, and the type is in the call.
#[test]
fn the_type_in_front_of_a_trait_is_self() {
    let start = "trait Num { fn read(b: &[u8]) -> Self; fn tried(b: &[u8]) -> Option<Self>; fn size(&self) -> usize; fn row() -> Self::Row; }
        impl Num for u32 { fn read(b: &[u8]) -> u32 { 1 } } struct Page; impl Num for Page { fn read(b: &[u8]) -> Self { Page } }
        fn f<T: Num>(b: &[u8]) {";
    check(
        start,
        &[
            ("<u32 as Num>::read(b)", "u32"),
            ("<u32 as Num>::tried(b)", "Option<u32>"),
            ("<Page as Num>::read(b)", "crate::Page"),
            ("<Vec<u8> as Num>::read(b)", "Vec<u8>"),
            ("<T as Num>::read(b)", "<T>"),
            ("<u32 as Num>::size(&1)", "usize"),
        ],
    );
}

#[test]
fn a_time_has_a_type() {
    check(
        "fn f(file: &std::fs::File) -> std::io::Result<()> {",
        &[
            ("tokio::time::Instant::now()", "tokio::time::Instant"),
            ("std::time::Instant::now()", "std::time::Instant"),
            ("std::time::SystemTime::UNIX_EPOCH", "std::time::SystemTime"),
            ("std::time::UNIX_EPOCH", "std::time::SystemTime"),
            ("file.metadata()?.modified()?", "std::time::SystemTime"),
        ],
    );
}
