//! Checks that we know the libraries that many programs use.

mod support;

use std::collections::HashSet;

use support::{all_are_found, full, look, none_are_found};
use zeroday_ast::{Package, Project};
use zeroday_flow::{Options, Taint, call, find_routes, web_request_params};

/// What reads files, and what changes them.
const FILES: &[&str] = &["std::fs::File::open", "std::fs::File::create"];

/// Every piece of `bad` has one way from a visitor to a function like those in `sinks`, and
/// those of `fine` have none.
#[track_caller]
fn check(sinks: &[&'static str], bad: &[&str], fine: &[&str]) {
    let taint = Taint::new().source(web_request_params());
    let add = |taint: Taint, sink: &&'static str| taint.sink(call(sink).arg(0));
    let taint = sinks.iter().fold(taint, add);
    let count = |code: &str| look(&taint, &full(code)).routes.len();
    let all = bad.iter().map(|code| (code, 1));
    let all = all.chain(fine.iter().map(|code| (code, 0)));
    let wrong: Vec<_> = all
        .filter(|(code, wanted)| count(code) != *wanted)
        .collect();
    assert!(wrong.is_empty(), "should have another number: {wrong:#?}");
}

/// A `*` brings what its module has, and hides nothing else.
#[test]
fn a_star_of_the_standard_library_hides_no_file() {
    let bad = [
        "use std::io::prelude::*; f { std::fs::File::open(p.name); }",
        "use std::io::prelude::*; use std::fs::File; f { File::open(p.name); }",
        "use std::cmp::Ordering::*; use std::fs; f { fs::File::open(p.name); }",
        "use std::fs::*; f { File::open(p.name); }",
    ];
    let fine = ["use std::fs::*; struct File; f { File::open(p.name); }"];
    check(&FILES[..1], &bad, &fine);
}

/// A name like this, as an input of a function.
fn with_input(ty: &str) -> String {
    format!("fn f(x: {ty}) {{ sqlx::query(&x.name()); }}")
}

#[test]
fn types_of_web_frameworks() {
    let bad = [
        // The packages that a framework is made of.
        "&mut salvo_core::Request",
        "salvo_oapi::extract::JsonBody<P>",
        "salvo_oapi::extract::PathParam<String>",
        "actix_http::Request",
        "axum_core::extract::Request",
        "Valid<axum_extra::extract::OptionalQuery<P>>",
        "axum_typed_multipart::TypedMultipart<P>",
        "garde_actix_web::web::Json<P>",
        "poem_openapi::payload::PlainText<String>",
        "poem_openapi::param::Header<String>",
        "&rocket_http::uri::Origin<'_>",
        "serde_qs::web::QsQuery<P>",
        // Others.
        "aws_lambda_events::event::apigw::ApiGatewayProxyRequest",
        "lambda_runtime::LambdaEvent<Value>",
        "dropshot::TypedBody<P>",
        "dropshot::Header<P>",
        "&fastly::Request",
        "&gotham::state::State",
        "jsonrpsee::types::Params<'_>",
        "&mut pingora::proxy::Session",
        "&rouille::Request",
        "socketioxide::extract::Data<P>",
        "spin_sdk::http::IncomingRequest",
        "&mut tiny_http::Request",
        "&mut trillium::Conn",
        "viz::types::Params<P>",
        "worker::RouteContext<()>",
    ];
    let bad = bad.map(with_input);
    all_are_found(&bad.each_ref().map(String::as_str));
    // Names that mean something else in other places.
    let fine = [
        "axum::extract::State<App>",
        "clap::Params",
        "config::Header",
        "salvo_oapi::extract::PathParam<u32>",
        "fastly::http::body::StreamingBody",
        "http_types::Request",
        "my_plan::Conn",
        "pingora::server::Server",
        "rocket::http::Header<'_>",
        "session::Session",
        "web::Data<App>",
    ];
    let fine = fine.map(with_input);
    none_are_found(&fine.each_ref().map(String::as_str));
}

#[test]
fn bodies_by_attribute() {
    all_are_found(&["#[handler] async fn f(body: String) { sqlx::query(&body); }"]);
    none_are_found(&["#[test_case] async fn f(body: String) { sqlx::query(&body); }"]);
}

#[test]
fn inputs_of_graphql() {
    all_are_found(&[
        "#[Object] impl Query { async fn user(&self, name: String) { sqlx::query(&name); } }",
        "#[async_graphql::Object(cache_control(max_age = 5))] impl Query {
            async fn user(&self, ctx: &Context<'_>, #[graphql(default)] by: Order) { sqlx::query(&by.name); } }",
        "#[ComplexObject] impl User { async fn posts(&self, tag: Option<String>) { sqlx::query(&tag?); } }",
        "#[Subscription] impl S { async fn news(&self, tag: String) { sqlx::query(&tag); } }",
        "#[graphql_object(context = Db)] impl Query { fn user(name: String, db: &Db) { sqlx::query(&name); } }",
        "#[juniper::graphql_object] impl Query { fn user(&self, context: &Db, name: String) { sqlx::query(&name); } }",
        // This is no context.
        "#[Object] impl Query { async fn user(&self, context: String) { sqlx::query(&context); } }",
    ]);
    none_are_found(&[
        "#[Object] impl Query { async fn user(&self, ctx: &Context<'_>) { sqlx::query(&ctx.name()); } }",
        "#[Object] impl Query { async fn user(&self, id: u32) { sqlx::query(&format!(\"{id}\")); } }",
        "#[Object] impl Query { async fn user(&self) { sqlx::query(&self.name); } }",
        "#[Object] impl Query { #[graphql(skip)] async fn user(&self, name: String) { sqlx::query(&name); } }",
        "#[graphql_object] impl Query { fn user(context: &Db) { sqlx::query(&context.name); } }",
        "#[graphql_object] impl Query { fn user(#[graphql(context)] db: &Db) { sqlx::query(&db.name); } }",
        "impl Query { async fn user(&self, name: String) { sqlx::query(&name); } }",
    ]);
}

#[test]
fn functions_that_run_on_the_server() {
    all_are_found(&[
        "#[server] pub async fn add(name: String) -> R { sqlx::query(&name); }",
        "#[leptos::server(Add, \"/api\")] pub async fn add(name: String) -> R { sqlx::query(&name); }",
    ]);
    none_are_found(&[
        "#[server] pub async fn add(id: u32) -> R { sqlx::query(&format!(\"{id}\")); }",
        "#[client] pub async fn add(name: String) -> R { sqlx::query(&name); }",
    ]);
}

#[test]
fn databases() {
    all_are_found(&[
        "fn f(db: &mut tiberius::Client<T>, Query(p): Query<P>) { db.simple_query(&p.name).await?; }",
        "use bb8_tiberius::ConnectionManager; f { let mut db = pool.get().await?; db.query(&p.name, &[]).await?; }",
        "f { let q = tiberius::Query::new(&p.name); }",
        "f { let db = scylla::SessionBuilder::new().build().await?; db.query_unpaged(&p.name, &[]).await?; }",
        "fn f(db: State<clickhouse::Client>, Query(p): Query<P>) { db.query(&p.name).execute().await?; }",
        "fn f(db: odbc_api::Connection<'_>, Query(p): Query<P>) { db.execute(&p.name, (), None)?; }",
        "f { let db = turso::Builder::new_local(\"a\").build().await?.connect()?; db.query(&p.name, ()).await?; }",
        "f { let e = sea_orm::sea_query::Expr::cust(&p.sort); }",
        "f { graph.execute(neo4rs::query(&p.name)).await?; }",
        "fn f(db: Surreal<Any>, Query(p): Query<P>) { db.query(&p.name).await?; } use surrealdb::Surreal;",
        "f { let ctx = datafusion::prelude::SessionContext::new(); ctx.sql(&p.name).await?; }",
        "fn f(db: worker::D1Database, Query(p): Query<P>) { db.prepare(&p.name); }",
    ]);
    // The values go to the database apart from the command, and other types have methods
    // with these names too.
    none_are_found(&[
        "fn f(db: &mut tiberius::Client<T>, Query(p): Query<P>) { db.query(\"a\", &[&p.name]).await?; }",
        "f { let db = scylla::SessionBuilder::new().build().await?; db.query_unpaged(\"a\", (&p.name,)).await?; }",
        "fn f(db: State<clickhouse::Client>, Query(p): Query<P>) { db.query(\"a\").bind(&p.name).execute().await?; }",
        "f { graph.execute(neo4rs::query(\"a\").param(\"name\", &p.name)).await?; }",
        "f { let e = sea_orm::sea_query::Expr::cust_with_values(\"a = $1\", [&p.name]); }",
        "fn f(db: Surreal<Any>, Query(p): Query<P>) { db.query(\"a\").bind(&p).await?; } use surrealdb::Surreal;",
        "f { let ctx = Page::new(); ctx.sql(&p.name); }",
        "fn f(db: worker::kv::KvStore, Query(p): Query<P>) { db.get(&p.name); }",
    ]);
}

#[test]
fn files_and_folders() {
    check(
        FILES,
        &[
            "f { fs_err::tokio::read(&p.name).await; }",
            "f { async_fs::write(&p.name, data).await; }",
            "f { smol::fs::File::open(&p.name).await; }",
            "f { for e in walkdir::WalkDir::new(&p.name) {} }",
            "f { let all = glob::glob(&p.name); }",
            "f { image::open(&p.name); }",
            "f { let i = image::load_from_memory(b)?; i.thumbnail(9, 9).save(&p.name)?; }",
            "f { csv::ReaderBuilder::new().has_headers(true).from_path(&p.name); }",
            "f { rusqlite::Connection::open(&p.name); }",
            "f { rocksdb::DB::open(&options, &p.name); }",
            "f { gotham::handler::FileHandler::new(&p.name); }",
            "f { git2::Repository::open(&p.name); }",
            "f { let t = tempfile::NamedTempFile::new()?; t.persist(&p.name)?; }",
            "f { fs_extra::dir::copy(\"a\", &p.name, &options); }",
            "f { NamedFile::open(&p.name).await; } use salvo::fs::NamedFile;",
            "f { rouille::match_assets(&request, &p.name); }",
            "f { warp::fs::file(p.name); }",
        ],
        &[
            "f { cap_std::fs::Dir::open(&dir, &p.name); }",
            "f { door.open(&p.name); }",
            "f { game::Connection::open(&p.name); }",
            "f { csv::ReaderBuilder::new().from_reader(p.name.as_bytes()); }",
            "f { rocksdb::DB::open(&p.options, \"a\"); }",
            "f { doc.save(&p.name); }",
            "f { memmap2::Mmap::map(&p.file); }",
            "f { tempfile::NamedTempFile::new_in(&p.name)?; }",
        ],
    );
}

#[test]
fn programs() {
    check(
        &["std::process::Command::new"],
        &[
            "f { duct::cmd(\"sh\", &[\"-c\", &p.name]).run(); }",
            "f { subprocess::Exec::cmd(\"sh\").arg(\"-c\").arg(&p.name).join(); }",
            "f { subprocess::Exec::shell(&p.name).join(); }",
            "f { let sh = xshell::Shell::new()?; sh.cmd(&p.name).run()?; }",
            "f { let mut c = portable_pty::CommandBuilder::new(\"sh\"); c.arg(\"-c\"); c.arg(&p.name); }",
            "fn f(s: &openssh::Session, Query(p): Query<P>) { s.raw_command(&p.name).output().await; }",
            "use ssh2::Session; f { let mut c = session.channel_session()?; c.exec(&p.name)?; }",
            "use russh::client; f { let mut c = session.channel_open_session().await?; c.exec(true, p.name).await?; }",
            "fn f(d: Docker, Query(p): Query<P>) {
                d.create_exec(\"web\", CreateExecOptions { cmd: Some(vec![\"sh\", \"-c\", &p.name]), ..o }).await?; } use bollard::Docker;",
        ],
        &[
            "f { let mut c = pool.get()?; c.exec(&p.name)?; }",
            "f { page.shell(&p.name); }",
            "f { store::Exec::cmd(&p.name); }",
            "fn f(d: Docker, Query(p): Query<P>) { d.stop_container(&p.name, None).await?; } use bollard::Docker;",
        ],
    );
}

#[test]
fn requests() {
    check(
        &["reqwest::Client::get"],
        &[
            "f { wreq::Client::new().get(&p.name).send().await?; }",
            "f { wreq::Client::new().request(Method::GET, &p.name).send().await?; }",
            "f { reqwest_eventsource::EventSource::get(&p.name); }",
            "f { suppaftp::FtpStream::connect(&p.name)?; }",
            "f { suppaftp::tokio::AsyncFtpStream::connect(&p.name).await?; }",
            "f { lettre::SmtpTransport::relay(&p.name)?; }",
            "f { redis::Client::open(p.name)?; }",
            "f { git2::Repository::clone(&p.name, \"a\")?; }",
            "use headless_chrome::Browser; f { let tab = browser.new_tab()?; tab.navigate_to(&p.name)?; }",
            "f { worker::Fetch::Url(p.name.parse()?).send().await?; }",
            "f { spin_sdk::http::Request::get(&p.name).build(); }",
        ],
        &[
            "f { map.get(&p.name); }",
            "f { redis::Client::open(\"a\")?.get_connection()?.get(&p.name)?; }",
            "f { git2::Repository::clone(\"a\", &p.name)?; }",
            "f { spin_sdk::http::Request::post(\"https://a.com\", p.name); }",
            "f { lettre::Message::builder().subject(&p.name); }",
            "f { ship.navigate_to(&p.name)?; }",
        ],
    );
}

/// Your own modules can have the name of a library.
#[test]
fn own_modules_with_a_familiar_name() {
    check(
        FILES,
        &[
            "mod trash { pub fn delete(id: &str) { std::fs::remove_file(id); } } f { crate::trash::delete(&p.name); }",
            "mod other { pub use trash; } f { crate::other::trash::delete(&p.name); }",
        ],
        &[
            "mod trash { pub fn delete(id: &str) { log(id); } } f { crate::trash::delete(&p.name); }",
        ],
    );
}

/// The first input of these is the one that matters, also in `Type::function(..)`.
#[test]
fn the_second_input_of_a_function_without_self() {
    check(
        &["std::fs::File::create"],
        &[
            "f { atomicwrites::AtomicFile::new(&p.name, options); }",
            "f { tantivy::Index::create_in_dir(&p.name, schema); }",
            "f { rusqlite::Connection::open_with_flags(&p.name, flags); }",
            "f { redb::Builder::create(&builder, &p.name); }",
        ],
        &[
            "f { atomicwrites::AtomicFile::new(\"a\", p.options); }",
            "f { tantivy::Index::create_in_dir(\"a\", p.schema); }",
            "f { rusqlite::Connection::open_with_flags(\"a\", p.flags); }",
            "f { libsql::Builder::new_remote_replica(\"a\", p.address, p.token); }",
        ],
    );
}

/// A rule can ask only for what changes a file, or only for what reads one.
#[test]
fn reads_and_writes() {
    let writes = [
        "f { std::fs::File::create(&p.name); }",
        "f { std::fs::OpenOptions::new().read(true).open(&p.name); }",
        "f { std::fs::copy(\"a\", &p.name); }",
        "f { std::fs::rename(&p.name, \"a\"); }",
        "f { std::os::unix::fs::symlink(&p.name, \"a\"); }",
        "f { tokio::fs::remove_dir_all(&p.name).await; }",
        "f { fs_extra::file::copy(\"a\", &p.name, &options); }",
        "f { csv::Writer::from_path(&p.name); }",
        "f { rusqlite::Connection::open(&p.name); }",
        "f { git2::Repository::clone(\"a\", &p.name); }",
    ];
    let reads = [
        "f { std::fs::File::open(&p.name); }",
        "f { std::fs::copy(&p.name, \"a\"); }",
        "f { std::fs::read_dir(&p.name); }",
        "f { tokio::fs::metadata(&p.name).await; }",
        "f { fs_extra::file::copy(&p.name, \"a\", &options); }",
        "f { csv::Reader::from_path(&p.name); }",
        "f { walkdir::WalkDir::new(&p.name); }",
        "f { redb::ReadOnlyDatabase::open(&p.name); }",
    ];
    check(&["std::fs::File::create"], &writes, &reads);
    check(&["std::fs::File::open"], &reads, &writes);
}

/// Many programs have a `Document` of their own. Without an import that we can see, it is
/// only the one of a library if the project uses that library.
#[test]
fn names_of_libraries_that_nobody_uses() {
    let count = |sink: &'static str, code: &str, uses: &str| {
        let taint = Taint::new()
            .source(web_request_params())
            .sink(call(sink).arg(0));
        let package = Package {
            name: "app".to_owned(),
            dependencies: HashSet::from([uses.to_owned()]),
            ..Package::default()
        };
        let file = ("src/lib.rs".to_owned(), zeroday_rust::read(full(code)));
        let project = Project::new(vec![file], vec![package], zeroday_libraries::known());
        let found = find_routes(&project, &taint, Options::default());
        found.routes.len()
    };
    let read = "std::fs::File::open";
    let load = "use editor::*; f { Document::load(&p.name); }";
    assert_eq!(count(read, load, "editor"), 0);
    assert_eq!(count(read, load, "lopdf"), 1);
    let get = "reqwest::Client::get";
    let tab = "f { let tab = window.new_tab()?; tab.navigate_to(&p.name)?; }";
    assert_eq!(count(get, tab, "editor"), 0);
    assert_eq!(count(get, tab, "headless_chrome"), 1);
    // The standard library is always there, and a full name says it all.
    let own = "use editor::*; f { File::open(&p.name); }";
    assert_eq!(count(read, own, "editor"), 1);
    let named = "f { facade::lopdf::Document::load(&p.name); }";
    assert_eq!(count(read, named, "facade"), 1);
}

/// Methods that put two values next to each other.
#[test]
fn pairs() {
    let with = |body: &str| format!("fn f(Json(names): Json<Vec<String>>) {{ {body} }}");
    let each =
        |all: &str, value: &str| with(&format!("for (a, b) in {all} {{ sqlx::query({value}); }}"));
    let bad = [
        each("names.iter().enumerate()", "b"),
        each("fixed().iter().zip(names.iter())", "b"),
        each("names.iter().zip(fixed().iter())", "a"),
        with("for pair in names.iter().enumerate() { sqlx::query(pair.1); }"),
        with("for pair in names.iter().enumerate() { sqlx::query(&format!(\"{pair:?}\")); }"),
        with(
            "let q: Vec<_> = names.iter().enumerate().map(|(_, n)| n).collect(); sqlx::query(&q[0]);",
        ),
    ];
    let fine = [
        each("names.iter().enumerate()", "a"),
        each("fixed().iter().zip(names.iter())", "a"),
        with(
            "let q: Vec<_> = names.iter().enumerate().map(|(i, _)| format!(\"${i}\")).collect(); sqlx::query(&q[0]);",
        ),
    ];
    let [bad, fine] =
        [&bad[..], &fine[..]].map(|all| all.iter().map(String::as_str).collect::<Vec<_>>());
    check(&["sqlx::query"], &bad, &fine);
}

/// What another server says is not what the visitor sent.
#[test]
fn answers_of_other_servers() {
    let with = |field: &str| {
        format!(
            "struct Api {{ client: Arc<reqwest::Client> }}
            impl Api {{ async fn user(&self, code: &str) {{
                let user: User = self.client.post(\"https://a.com\").form(&[(\"code\", code)])
                    .send().await?.error_for_status()?.json().await?;
                sqlx::query({field});
            }} }}
            fn f(Query(p): Query<P>, api: Api) {{ api.user(&p.name).await; }}"
        )
    };
    check(&["sqlx::query"], &[&with("code")], &[&with("&user.name")]);
}

/// These functions only set up a server. We follow the code that answers by itself.
#[test]
fn servers_of_tonic() {
    let with = |body: &str| {
        format!(
            "use tonic::{{Request, Status, transport::Server, service::RoutesBuilder}};
            fn check(r: Request<()>) -> Result<Request<()>, Status> {{ Ok(r) }}
            async fn main() {{ {body} }}"
        )
    };
    none_are_found(&[
        &with("let mut routes = RoutesBuilder::default();
            routes.add_service(tonic::codegen::InterceptedService::new(Svc::new(1), move |r| check(r)));
            let router = routes.routes().into_axum_router();
            axum::serve(listener, router).await; sqlx::query(&router);"),
        &with("let r = Server::builder().add_service(Svc::with_interceptor(svc, check)).serve(addr).await;
            sqlx::query(&r);"),
    ]);
}

/// Only letters, digits and a few signs come out of these.
#[test]
fn texts_that_are_encoded() {
    none_are_found(&[
        "f { let q = hex::encode(&p.name); sqlx::query(&q); }",
        "use hex::encode_upper as up; f { sqlx::query(&up(&p.name)); }",
        "f { sqlx::query(&base64::encode(&p.name)); }",
        "use base64::prelude::*; f { sqlx::query(&BASE64_STANDARD.encode(&p.name)); }",
        "use base64::{Engine, engine::general_purpose::STANDARD as B64}; f { sqlx::query(&B64.encode(&p.name)); }",
        "f { let q = (&base64::engine::general_purpose::URL_SAFE_NO_PAD).encode(&p.name); sqlx::query(&q); }",
        "f { sqlx::query(&data_encoding::BASE32.encode(p.name.as_bytes())); }",
    ]);
    all_are_found(&[
        "f { let q = hex::decode(&p.name)?; sqlx::query(&String::from_utf8(q)?); }",
        "use base64::prelude::*; f { let q = BASE64_STANDARD.decode(&p.name)?; sqlx::query(&String::from_utf8(q)?); }",
        "use base64::prelude::*; f { let mut q = String::new(); BASE64_STANDARD.encode_string(&p.name, &mut q); q.push_str(&p.name); sqlx::query(&q); }",
        "mod hex { pub fn encode(s: &str) -> String { s.trim().to_owned() } } f { sqlx::query(&hex::encode(&p.name)); }",
        "f { let q = html_escape::encode_text(&p.name); sqlx::query(&q); }",
        "f { let q = CODEC.encode(&p.name); sqlx::query(&q); }",
        // One of the project, and not of the `*`.
        "use base64::prelude::*; static CODEC: other::Codec = other::new(); f { sqlx::query(&CODEC.encode(&p.name)); }",
    ]);
}

/// Nobody can choose what comes out of a hash.
#[test]
fn hashes() {
    none_are_found(&[
        "use sha2::{Digest, Sha256}; f { let q = hex::encode(Sha256::digest(&p.name)); sqlx::query(&q); }",
        "use sha2::{Digest, Sha256}; fn add(h: &mut Sha256, x: &[u8]) { h.update(x); }
        f { let mut h = Sha256::new(); h.update(b\"a\"); add(&mut h, p.name.as_bytes()); let q = format!(\"a{:x}\", h.finalize()); sqlx::query(&q); }",
        "use hmac::{Hmac, Mac}; type H = Hmac<sha2::Sha256>;
        f { let mut h = H::new_from_slice(KEY)?; h.update(p.name.as_bytes()); let q = hex::encode(h.finalize().into_bytes()); sqlx::query(&q); }",
        "f { let q = blake3::hash(p.name.as_bytes()).to_hex().to_string(); sqlx::query(&q); }",
    ]);
    all_are_found(&[
        "f { let mut m = rustc_hash::FxHashMap::default(); m.insert(1, p.name); sqlx::query(&m[&1]); }",
        // Anything can come after the text of a hash.
        "f { let mut q = blake3::hash(b\"a\").to_hex(); q.push_str(&p.name); sqlx::query(&q); }",
        "f { let mut q = blake3::hash(b\"a\").to_hex()[..8].to_owned(); q.push_str(&p.name); sqlx::query(&q); }",
        "f { let q: String = blake3::hash(b\"a\").to_hex().chars().chain(p.name.chars()).collect(); sqlx::query(&q); }",
        // This only holds the text, like any other list.
        "use sha2::digest::generic_array::GenericArray; f { let a = GenericArray::from_slice(p.name.as_bytes()); sqlx::query(a.as_str()); }",
        // Your own method gives the text that it gets.
        "trait With { fn with(&self, x: &str) -> String; } impl<T> With for T { fn with(&self, x: &str) -> String { x.to_owned() } }
        f { let q = sha2::Sha256::digest(b\"a\").with(&p.name); sqlx::query(&q); }",
        // This `Sha256` is your own, and it only has the name.
        "struct Sha256(String); impl Sha256 { fn new() -> Self { Sha256(x()) } fn add(&mut self, x: String) { self.0 = x; } }
        f { let mut h = Sha256::new(); h.add(p.name); sqlx::query(&h.0); }",
    ]);
}

/// To find something by its name does not give back the name.
#[test]
fn lookups_by_key() {
    none_are_found(&[
        "fn get(c: &moka::Cache<String, String>, x: &str) -> String { c.get(x).unwrap() }
        f { let q = get(&CACHE, &p.name); sqlx::query(&q); }",
        // Some type has its own `get`, but that one does not give back the name either.
        "struct Own; impl Own { fn get(&self, x: &str) -> String { read(1) } }
        f { let q = load().and_then(|v| v.get(&p.name).cloned()); sqlx::query(&q); }",
    ]);
    all_are_found(&[
        "fn get(c: &moka::Cache<String, String>) -> String { c.get(\"a\").unwrap() }
        f { let mut c = moka::Cache::new(9); c.insert(\"a\", p.name); let q = get(&c); sqlx::query(&q); }",
        "struct Own; impl Own { fn get(&self, x: &str) -> String { x.to_owned() } }
        f { let q = load().and_then(|v| v.get(&p.name).cloned()); sqlx::query(&q); }",
    ]);
}

/// With `unknown_is_clean`, only methods that we know pass anything on.
#[test]
fn methods_that_look_at_the_ends_of_a_list() {
    let taint = support::sql().unknown_is_clean();
    let all = [
        (
            "VecDeque<String>",
            "all.push_back(p.name)",
            "all.front().unwrap()",
        ),
        (
            "VecDeque<String>",
            "all.push_back(p.name)",
            "all.back_mut().unwrap()",
        ),
        (
            "Vec<String>",
            "all.push(p.name)",
            "all.split_first().unwrap().0",
        ),
        (
            "BinaryHeap<String>",
            "all.push(p.name)",
            "all.into_sorted_vec()[0]",
        ),
        (
            "BTreeMap<u8, String>",
            "all.insert(1, p.name)",
            "all.first_key_value().unwrap().1",
        ),
        (
            "BTreeMap<u8, String>",
            "all.insert(1, p.name)",
            "all.pop_last().unwrap().1",
        ),
        (
            "BTreeMap<u8, String>",
            "all.insert(1, p.name)",
            "all.range(1..2).next().unwrap().1",
        ),
    ];
    for (ty, add, read) in all {
        let code = |add: &str| {
            full(&format!(
                "use std::collections::*; f {{ let mut all: {ty} = Default::default(); {add}; \
                 sqlx::query({read}); }}"
            ))
        };
        assert_eq!(look(&taint, &code(add)).routes.len(), 1, "{read}");
        assert_eq!(look(&taint, &code("")).routes.len(), 0, "{read}");
    }
}
