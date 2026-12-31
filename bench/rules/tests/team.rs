//! Code that breaks each rule of the team, and code that keeps it.

use zeroday::check;

const LIB: &str = "mod audit; mod auth; mod page; pub mod shop; mod store;";
const AUDIT: &str = "pub fn write(what: &str) { println!(\"{what}\"); }";
const AUTH: &str = "pub struct User { pub id: u64 }
    pub fn may_delete(user: &User) -> Result<(), String> {
        if user.id == 1 { Ok(()) } else { Err(\"no\".to_owned()) }
    }";
const LOGIN: &str = "
    pub async fn require_login(request: Request, next: Next) -> Response { next.run(request).await }";
const PAGE: &str =
    "pub fn show_order(order: crate::store::Order) -> String { order.id.to_string() }";
const STORE: &str = "pub struct Order { pub id: u64, pub owner: u64 }
    pub fn delete(id: u64) -> Result<(), String> { println!(\"{id}\"); Ok(()) }
    pub fn find_order(id: u64) -> Order { Order { id, owner: 1 } }
    pub fn list_orders(count: usize) -> Vec<Order> { Vec::with_capacity(count) }";

/// Tries a rule on a shop with some more code. Each case has the number of findings.
#[track_caller]
fn tries(id: &str, start: &str, cases: &[(usize, &str)]) {
    for (count, code) in cases {
        println!("{code}");
        let mut rules = bench_rules::team().into_iter();
        check(rules.find(|rule| rule.id() == id).unwrap())
            .file("src/lib.rs", LIB)
            .file("src/audit.rs", AUDIT)
            .file("src/auth.rs", &format!("{AUTH}{LOGIN}"))
            .file("src/page.rs", PAGE)
            .file("src/store.rs", STORE)
            .file("src/shop.rs", &format!("{start} {code}"))
            .finds(*count);
    }
}

#[test]
fn ask_before_delete() {
    let start = "use crate::{audit, auth::{self, User}, store}; type Answer = Result<(), String>;
        fn ask(user: &User) -> Answer { auth::may_delete(user)?; Ok(()) }";
    let shop = |body: &str| format!("{start} pub fn a(user: User, id: u64) -> Answer {{ {body} }}");
    for body in [
        "auth::may_delete(&user)?; store::delete(id)?; audit::write(\"a\"); Ok(())",
        // In a helper.
        "ask(&user)?; store::delete(id)?; audit::write(\"a\"); Ok(())",
        "if let Err(error) = ask(&user) { return Err(error); } store::delete(id)?; audit::write(\"a\"); Ok(())",
        "match ask(&user) { Ok(()) => { store::delete(id)?; audit::write(\"a\"); Ok(()) } Err(error) => Err(error) }",
        // In a closure.
        "ask(&user)?; [1, id].into_iter().try_for_each(|id| { store::delete(id)?; audit::write(\"a\"); Ok(()) })",
        "ask(&user)?; std::thread::spawn(move || { store::delete(id).unwrap(); audit::write(\"a\"); }); Ok(())",
        // It only needs a line in the log if it went well.
        "ask(&user)?; let result = store::delete(id); audit::write(\"a\"); result",
        "ask(&user)?; match store::delete(id) { Ok(()) => audit::write(\"a\"), Err(error) => return Err(error) } Ok(())",
    ] {
        tries("ask-before-delete", "", &[(0, &shop(body))]);
    }
    for body in [
        "store::delete(id)?; audit::write(\"a\"); Ok(())",
        "if let Err(error) = ask(&user) { println!(\"{error}\"); store::delete(id)?; audit::write(\"a\"); } Ok(())",
        // It asks, and then does it anyway.
        "let _ = ask(&user); store::delete(id)?; audit::write(\"a\"); Ok(())",
        "if ask(&user).is_err() { println!(\"no\"); } store::delete(id)?; audit::write(\"a\"); Ok(())",
        "store::delete(id)?; ask(&user)?; audit::write(\"a\"); Ok(())",
        "if id > 9 { ask(&user)?; } store::delete(id)?; audit::write(\"a\"); Ok(())",
        // No line in the log on one of the ways.
        "ask(&user)?; store::delete(id)?; if id > 9 { return Ok(()); } audit::write(\"a\"); Ok(())",
        "ask(&user)?; store::delete(id)",
    ] {
        tries("ask-before-delete", "", &[(1, &shop(body))]);
    }
    // It is gone, whatever the visitor gets to see.
    let handler = |body: &str| {
        format!(
            "{start} pub fn a(user: User, id: u64) -> axum::http::StatusCode {{
                if ask(&user).is_err() {{ return StatusCode::FORBIDDEN; }}
                if store::delete(id).is_err() {{ return StatusCode::NOT_FOUND; }} {body} StatusCode::CONFLICT }}
            use axum::http::StatusCode;"
        )
    };
    tries("ask-before-delete", "", &[(1, &handler(""))]);
    tries(
        "ask-before-delete",
        "",
        &[(0, &handler("audit::write(\"a\");"))],
    );
}

#[test]
fn no_wait_with_lock() {
    let start = "use std::sync::{Arc, Mutex, MutexGuard};
        pub struct Cart { pub items: Mutex<Vec<u64>>, pub shared: Arc<Mutex<Vec<u64>>>, pub all: tokio::sync::Mutex<Vec<u64>> }
        impl Cart { fn items(&self) -> MutexGuard<'_, Vec<u64>> { self.items.lock().unwrap() } }
        async fn send(count: usize) { println!(\"{count}\"); }";
    let shop = |body: &str| format!("{start} pub async fn a(cart: &Cart) {{ {body} }}");
    for body in [
        "let items = cart.items.lock().unwrap(); send(items.len()).await;",
        "let items = cart.shared.lock().unwrap(); send(items.len()).await;",
        "let items = cart.items(); send(items.len()).await;",
        "let _items = cart.items.lock().unwrap(); send(1).await;",
        "let Ok(items) = cart.items.lock() else { return }; send(items.len()).await;",
        "let items = cart.items.lock().unwrap(); tokio::join!(send(items.len()), send(2));",
        // Without a variable, it is there until the end of all of this.
        "send(cart.items.lock().unwrap().len()).await;",
        "if let Some(item) = cart.items.lock().unwrap().pop() { send(item as usize).await; }",
        "while let Some(item) = cart.items.lock().unwrap().pop() { send(item as usize).await; }",
        "for item in cart.items.lock().unwrap().iter() { send(*item as usize).await; }",
        "match cart.items.lock() { Ok(items) => send(items.len()).await, Err(_) => {} }",
    ] {
        tries("no-wait-with-lock", "", &[(1, &shop(body))]);
    }
    for body in [
        "let count = cart.items.lock().unwrap().len(); send(count).await;",
        "let count = { let items = cart.items.lock().unwrap(); items.len() }; send(count).await;",
        "let items = cart.items.lock().unwrap(); let count = items.len(); drop(items); send(count).await;",
        "let item = cart.items.lock().unwrap().pop(); if let Some(item) = item { send(item as usize).await; }",
        "if cart.items.lock().unwrap().is_empty() { send(0).await; }",
        "let _ = cart.items.lock().unwrap(); send(1).await;",
        // Made for this.
        "let items = cart.all.lock().await; send(items.len()).await;",
    ] {
        tries("no-wait-with-lock", "", &[(0, &shop(body))]);
    }
}

#[test]
fn keep_async_fast() {
    tries(
        "keep-async-fast",
        "use std::{io, time::Duration}; fn load() -> io::Result<String> { std::fs::read_to_string(\"prices\") }
        async fn send(count: usize) { println!(\"{count}\"); }",
        &[
            (1, "pub async fn a() { std::thread::sleep(Duration::from_secs(1)); }"),
            (1, "pub async fn a() -> io::Result<()> { let prices = load()?; send(prices.len()).await; Ok(()) }"),
            // The one that waits for it is fine.
            (1, "async fn read() -> usize { load().unwrap().len() } pub async fn a() { send(read().await).await; }"),
            (1, "pub fn a() { tokio::spawn(async { std::thread::sleep(Duration::from_secs(1)); }); }"),
            (0, "pub async fn a() { tokio::task::spawn_blocking(|| load().unwrap()).await.unwrap(); }"),
            (0, "pub async fn a() { tokio::task::spawn_blocking(load).await.unwrap().unwrap(); }"),
            (0, "pub async fn a() { std::thread::spawn(|| load().unwrap()); send(1).await; }"),
            // The closure of a helper goes there too.
            (
                0,
                "async fn slowly<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T { tokio::task::spawn_blocking(work).await.unwrap() }
                pub async fn a() { let prices = slowly(|| load().unwrap()).await; send(prices.len()).await; }",
            ),
            (0, "pub async fn a() { tokio::time::sleep(Duration::from_secs(1)).await; }"),
            (0, "pub fn a() -> io::Result<String> { load() }"),
        ],
    );
}

#[test]
fn runs_on_windows() {
    let link = "pub fn a() { std::os::unix::fs::symlink(\"a\", \"b\").unwrap(); }";
    for (count, when) in [
        (1, ""),
        (1, "#[cfg(feature = \"links\")]"),
        (1, "#[cfg(not(target_os = \"macos\"))]"),
        (0, "#[cfg(unix)]"),
        (0, "#[cfg(not(windows))]"),
        (0, "#[cfg(target_family = \"unix\")]"),
        (0, "#[cfg(all(unix, feature = \"links\"))]"),
        (
            0,
            "#[cfg(any(target_os = \"linux\", target_os = \"macos\"))]",
        ),
    ] {
        tries("runs-on-windows", "", &[(count, &format!("{when} {link}"))]);
        tries(
            "runs-on-windows",
            "",
            &[(count, &format!("{when} mod files {{ {link} }}"))],
        );
    }
    tries(
        "runs-on-windows",
        "",
        &[
            (
                1,
                "use std::os::unix; pub fn a() { unix::fs::symlink(\"a\", \"b\").unwrap(); }",
            ),
            (
                1,
                "use std::{fs::Metadata, os::unix::fs::MetadataExt}; pub fn a(file: &Metadata) -> u64 { file.ino() }",
            ),
            // This has to build on Windows too.
            (
                1,
                "pub fn a() { if cfg!(unix) { std::os::unix::fs::symlink(\"a\", \"b\").unwrap(); } }",
            ),
            (
                0,
                "pub fn a() { #[cfg(unix)] std::os::unix::fs::symlink(\"a\", \"b\").unwrap(); }",
            ),
            (
                0,
                "#[cfg(windows)] pub fn a() { std::os::windows::fs::symlink_file(\"a\", \"b\").unwrap(); }",
            ),
        ],
    );
    // The condition is in another file.
    let rule = || {
        bench_rules::team()
            .into_iter()
            .find(|rule| rule.id() == "runs-on-windows")
    };
    for (count, module) in [(1, "mod links;"), (0, "#[cfg(unix)] mod links;")] {
        check(rule().unwrap())
            .file("src/lib.rs", module)
            .file("src/links.rs", link)
            .finds(count);
    }
}

#[test]
fn needs_login() {
    let start = "use axum::{Router, extract::Path, middleware::{from_fn, from_fn_with_state}, routing::{get, post}};
        use crate::auth::{User, require_login};
        async fn list() -> &'static str { \"\" } async fn buy(Path(id): Path<u64>) -> String { id.to_string() }
        async fn pay(user: User) -> String { user.id.to_string() } async fn login() -> &'static str { \"\" }
        fn protected(app: Router) -> Router { app.layer(from_fn(require_login)) }";
    // A router that nobody uses would be reported too, so this is only there if it is used.
    let shop = "fn shop() -> Router { Router::new().route(\"/buy/{id}\", post(buy)) }";
    for (count, app) in [
        (1, "let app = shop();"),
        (0, "let app = shop().layer(from_fn(require_login));"),
        (
            0,
            "let app = shop().layer(from_fn_with_state(1, require_login));",
        ),
        (0, "let app = protected(shop());"),
        (
            0,
            "let app = Router::new().nest(\"/shop\", shop()).layer(from_fn(require_login));",
        ),
        (
            0,
            "let app = Router::new().route(\"/buy/{id}\", post(buy).layer(from_fn(require_login)));",
        ),
        // An input that only somebody with a login has.
        (0, "let app = Router::new().route(\"/pay\", post(pay));"),
        // Nobody can change something here, or is logged in yet.
        (
            0,
            "let app = Router::new().route(\"/\", get(list)).route(\"/login\", post(login));",
        ),
        // It is only around what is there before it.
        (
            1,
            "let app = Router::new().layer(from_fn(require_login)).route(\"/buy/{id}\", post(buy));",
        ),
        (
            1,
            "let app = protected(shop()).merge(Router::new().route(\"/other/{id}\", post(buy)));",
        ),
        // The same routes twice.
        (
            1,
            "let app = Router::new().nest(\"/a\", shop()).nest(\"/b\", protected(shop()));",
        ),
        // Only sometimes.
        (
            1,
            "let mut app = shop(); if port != 80 { app = app.layer(from_fn(require_login)); }",
        ),
    ] {
        let shop = if app.contains("shop()") { shop } else { "" };
        let code = format!(
            "{start} {shop} pub async fn run(listener: tokio::net::TcpListener, port: u16) {{ {app} axum::serve(listener, app).await.unwrap(); }}"
        );
        tries("needs-login", "", &[(count, &code)]);
    }
}

#[test]
fn only_the_owner() {
    let start = "use crate::{auth::User, page, store::{self, Order}};
        impl Order { fn is_of(&self, user: &User) -> bool { self.owner == user.id } }
        fn check(user: &User, order: &Order) -> Result<(), String> {
            if order.owner != user.id { return Err(\"no\".to_owned()); } Ok(())
        }";
    let shop = |body: &str| {
        format!(
            "{start} pub fn a(user: User, id: u64) -> Result<String, String> {{ let order = store::find_order(id); {body} }}"
        )
    };
    for body in [
        "if order.owner != user.id { return Err(\"no\".to_owned()); } Ok(page::show_order(order))",
        "if order.owner == user.id { Ok(page::show_order(order)) } else { Err(\"no\".to_owned()) }",
        "let is_owner = order.owner == user.id; if !is_owner { return Err(\"no\".to_owned()); } Ok(page::show_order(order))",
        "match order { order if order.owner == user.id => Ok(page::show_order(order)), _ => Err(\"no\".to_owned()) }",
        "check(&user, &order)?; Ok(page::show_order(order))",
        "if !order.is_of(&user) { return Err(\"no\".to_owned()); } Ok(page::show_order(order))",
    ] {
        tries("only-the-owner", "", &[(0, &shop(body))]);
    }
    for body in [
        "println!(\"{}\", user.id); Ok(page::show_order(order))",
        // Everybody else.
        "if order.owner == user.id { return Err(\"no\".to_owned()); } Ok(page::show_order(order))",
        // The number in the address is not the owner.
        "if id != user.id { return Err(\"no\".to_owned()); } Ok(page::show_order(order))",
        "let _ = check(&user, &order); Ok(page::show_order(order))",
        // Another order.
        "check(&user, &order)?; Ok(page::show_order(store::find_order(id + 1)))",
    ] {
        tries("only-the-owner", "", &[(1, &shop(body))]);
    }
}

#[test]
fn small_pages() {
    let start = "use axum::extract::Query; use crate::store; const MAX: usize = 100;
        #[derive(serde::Deserialize)] pub struct Page { count: usize, more: Option<usize> }
        impl Page { fn count(&self) -> usize { self.count.min(MAX) } }";
    for (count, body) in [
        (
            0,
            "store::list_orders(page.count.min(MAX)).len().to_string()",
        ),
        (0, "store::list_orders(page.count()).len().to_string()"),
        (
            0,
            "store::list_orders(page.more.unwrap_or(20).min(MAX)).len().to_string()",
        ),
        (
            0,
            "store::list_orders(page.more.map_or(20, |more| more.min(MAX))).len().to_string()",
        ),
        (
            0,
            "let count = page.count.clamp(1, MAX); store::list_orders(count).len().to_string()",
        ),
        (
            0,
            "if page.count > MAX { return String::new(); } store::list_orders(page.count).len().to_string()",
        ),
        (
            0,
            "let Page { count, .. } = page; if !(1..=MAX).contains(&count) { return String::new(); } store::list_orders(count).len().to_string()",
        ),
        (1, "store::list_orders(page.count).len().to_string()"),
        (
            1,
            "store::list_orders(page.more.unwrap_or(20)).len().to_string()",
        ),
        // At least so many.
        (
            1,
            "store::list_orders(page.count.max(MAX)).len().to_string()",
        ),
        // Nothing happens.
        (
            1,
            "if page.count > MAX { println!(\"a lot\"); } store::list_orders(page.count).len().to_string()",
        ),
    ] {
        let code =
            format!("{start} pub async fn a(Query(page): Query<Page>) -> String {{ {body} }}");
        tries("small-pages", "", &[(count, &code)]);
    }
}

#[test]
fn explain_the_api() {
    tries(
        "explain-the-api",
        "",
        &[
            (
                1,
                "/// Gives a price.\npub fn a() -> Result<u64, String> { Ok(1) }",
            ),
            (
                0,
                "/// Gives a price.\n///\n/// # Errors\n///\n/// If there is none.\npub fn a() -> Result<u64, String> { Ok(1) }",
            ),
            // Nobody else gets there.
            (0, "pub(crate) fn a() -> Result<u64, String> { Ok(1) }"),
            (
                0,
                "mod inner { pub fn a() -> Result<u64, String> { Ok(1) } }",
            ),
            (
                1,
                "mod inner { pub fn a() -> Result<u64, String> { Ok(1) } } pub use inner::a;",
            ),
            (
                1,
                "pub struct Price; impl Price { pub fn a(&self) -> std::io::Result<()> { Ok(()) } }",
            ),
            (
                0,
                "struct Price; impl Price { pub fn a(&self) -> std::io::Result<()> { Ok(()) } }",
            ),
            // The trait decided how this works.
            (
                0,
                "pub struct Price; impl std::fmt::Display for Price { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(\"1\") } }",
            ),
            (1, "#[deprecated] pub fn a() {}"),
            (
                1,
                "#[deprecated(since = \"1.2\", note = \"it is slow\")] pub fn a() {}",
            ),
            (
                0,
                "#[deprecated(since = \"1.2\", note = \"use `b`\")] pub fn a() {}",
            ),
            (0, "#[deprecated = \"use `b`\"] pub fn a() {}"),
        ],
    );
}
