//! Checks which values are a connection to a database, and what those do.

mod support;

use support::{all_are_found, none_are_found};

#[test]
fn connections_with_a_type() {
    all_are_found(&[
        "use tokio_postgres::GenericClient;
        async fn f<C: GenericClient>(c: &C, Query(p): Query<P>) { c.query(&p.name, &[]).await; }",
        "async fn f(c: &impl sqlx::Executor, Query(p): Query<P>) { c.fetch_all(&p.name); }",
        "async fn f<C>(c: &C, Query(p): Query<P>) where C: sqlx::Executor { c.fetch_all(&p.name); }",
        "fn f(c: &mut impl mysql::prelude::Queryable, Query(p): Query<P>) { c.query_drop(&p.name); }",
        "fn f(mut c: diesel::r2d2::PooledConnection<M>, Query(p): Query<P>) { c.batch_execute(&p.name); }",
        "fn f(c: rocket_db_pools::Connection<Db>, Query(p): Query<P>) { c.query(&p.name); } use postgres;",
        // Nobody wrote down what comes out of these.
        "use postgres; fn f(state: other::State, Query(p): Query<P>) { state.db.query(&p.name); }",
        "use postgres; struct Db; fn f(db: Db, Query(p): Query<P>) { db.open().query(&p.name); }",
        // Each of these is a part of something else.
        "use tokio_postgres::Client; struct App { all: HashMap<S, Arc<Client>> }
        fn f(a: App, Query(p): Query<P>) { a.all.get(\"a\").unwrap().query(&p.name); }",
        "use tokio_postgres::Client; f { let c = req().extensions().get::<Arc<Client>>().unwrap(); c.query(&p.name); }",
        "use tokio_postgres::Client; static DB: OnceCell<Client> = new(); f { DB.get().unwrap().query(&p.name); }",
        "use rusqlite::Connection; fn f(c: Arc<Mutex<Connection>>, Query(p): Query<P>) {
            let c = c.lock_owned().await; c.execute(&p.name, []); }",
        "use deadpool_sqlite::Pool; fn f(pool: Pool, Query(p): Query<P>) {
            pool.get().await?.interact(move |c| c.execute(&p.name, [])).await; }",
        "struct Repo<C> { c: C } impl<C: tokio_postgres::GenericClient> Repo<C> {
            fn find(&self, Query(p): Query<P>) { self.c.query(&p.name, &[]); } }",
        "use rusqlite::Connection; fn open() -> impl Deref<Target = Connection> { go() }
            f { open().execute(&p.name, []); }",
        "use rusqlite::Connection; trait Db { type Conn; } struct App; f { App::open().execute(&p.name, []); }
            impl App { fn open() -> <Self as Db>::Conn { go() } }",
        "use rusqlite; struct QueryStore; f { let c = QueryStore::open(1); c.execute(&p.name, []); }",
        // It leads to the connection inside.
        "struct Db(rusqlite::Connection); fn f(db: Db, Query(p): Query<P>) { db.execute(&p.name, []); }",
        // Another type also has that method.
        "struct Db(rusqlite::Connection); struct Job; impl Job { fn execute(&self, a: &str, b: B) {} }
        fn f(db: Db, Query(p): Query<P>) { db.execute(&p.name, []); }",
        "#[derive(Default)] struct Db(rusqlite::Connection);
        struct Job; impl Job { fn execute(&self, a: &str, b: B) {} }
        f { let db = Db::default(); db.execute(&p.name, []); }",
    ]);
    // A method that is not always there says nothing.
    let db = "struct Db(rusqlite::Connection); fn f(db: Db, Query(p): Query<P>) { db.execute(&p.name, []); }";
    let method = "fn execute(&self, a: &str, b: B) {}";
    none_are_found(&[
        &format!("{db} impl Db {{ {method} }}"),
        &format!("{db} trait Go {{ {method} }} impl Go for Db {{ {method} }}"),
    ]);
    all_are_found(&[
        &format!("{db} #[cfg(test)] impl Db {{ {method} }}"),
        &format!("{db} #[cfg(feature = \"mock\")] impl Db {{ {method} }}"),
        &format!("{db} impl Db {{ #[cfg(test)] {method} }}"),
        &format!(
            "{db} #[cfg(test)] mod tests {{ trait Go {{ {method} }} impl Go for super::Db {{ {method} }} }}"
        ),
    ]);
    none_are_found(&[
        // Another client, and only the name of the scheme.
        "const URL: &str = \"postgres://a\"; struct App { http: reqwest::Client }
        f { let a: App = app(); a.http.get(URL).query(&[(\"q\", &p.name)]).send(); }",
        "use rusqlite; fn f(c: elasticsearch::Client, Query(p): Query<P>) { c.find(1).query(&p.name); }",
        "use rusqlite; static HTTP: LazyLock<reqwest::Client> = new(); f { HTTP.get(U).query(&p.name); }",
        "use rusqlite; f { reqwest::Client::new().get(U).query(&p.name); }",
        "use rusqlite; f { client().get(U).query(&[(\"q\", &p.name)]); }",
        "fn f(mut s: rusqlite::Statement, Query(p): Query<P>) { s.query(&p.name); }",
        "struct Mail; impl Mail { fn prepare(&self, to: &str) {} } use sqlx;
        fn f(m: Mail, Query(p): Query<P>) { m.prepare(&p.name); }",
    ]);
    // It is a method of the trait, whichever type this is.
    none_are_found(&[
        "use rusqlite; trait Go { fn execute(&self, a: &str, b: B); }
        struct One; impl Go for One { fn execute(&self, a: &str, b: B) {} }
        struct Two; impl Go for Two { fn execute(&self, a: &str, b: B) {} }
        fn f(go: Box<dyn Go>, Query(p): Query<P>) { go.execute(&p.name, []); }",
    ]);
    // There is too much to read about `C`, so it can be one.
    let bounds = "C: Into<A>, ".repeat(1_000);
    let long = format!(
        "use rusqlite; fn f<C>(c: C, Query(p): Query<P>) where {bounds} {{ c.query(&p.name); }}"
    );
    all_are_found(&[&long]);
}

#[test]
fn a_query_of_diesel_is_no_connection() {
    // Here `execute` gets the connection, and we think that this holds the data.
    let with = |start: &str, uses: &str| {
        format!(
            "{uses} use postgres; f {{ let mut c = db(); c.save(p.name); {start}.execute(&mut c); }}"
        )
    };
    let query = |start: &str| with(start, "use diesel::prelude::*;");
    none_are_found(&[
        &query("diesel::update(users::table).filter(id.eq(1)).set(seen)"),
        &query("diesel::insert_into(users::table).values(a).on_conflict(id).do_nothing()"),
        &query("diesel::delete(users::table)"),
        &with(
            "replace_into(users::table).values(a)",
            "use diesel::dsl::*;",
        ),
        &with("update(users::table).set(seen)", "use diesel::update;"),
        // A macro has the import.
        &with("update(users::table).set(seen)", ""),
    ]);
    all_are_found(&[
        &query("connect(url).open()"),
        &query("pool.update(url).open()"),
        &with("update(url).open()", "use postgres_tools::update;"),
        // The text itself is still a problem.
        "use postgres; f { diesel::sql_query(&p.name).execute(&mut c); }",
    ]);
}

#[test]
fn a_connection_does_not_keep_the_data() {
    none_are_found(&[
        "use diesel::*; f { let mut c = pool()?; diesel::insert_into(users).values(&p).execute(&mut c)?;
        diesel::update(users).set(seen).execute(&mut c)?; }",
        "use postgres; f { let mut c = pool().get()?; c.execute(\"insert\", &[&p.name])?;
        let s = c.prepare(\"select\")?; c.query(&s, &[])?; }",
        "f { let t = db.begin()?; t.execute(sea_orm::Statement::from_sql_and_values(B, \"insert\", [p.name])); } use sqlx;",
        "use postgres; fn add(c: &mut postgres::Client, n: &str) { c.execute(\"insert\", &[n]); }
        f { let mut c = pool(); add(&mut c, &p.name); let s = c.prepare(\"select\")?; c.query(&s, &[])?; }",
        "f { db.execute(sqlx::query!(\"insert\", p.name)); } use sqlx;",
        "use diesel::*; f { let mut c = pool()?; let all = users.filter(like(&p.name)).load(&mut c)?;
        let t = tenants.first(&mut c)?; diesel::sql_query(t).execute(&mut c)?; }",
    ]);
    // One bug, and not two.
    all_are_found(&[
        "use postgres; f { let s = pool().prepare(&p.name)?; pool().query(&s, &[])?; }",
        "use rusqlite; f { let c = pool(); c.query_row(&p.name, [], |r| r.get(0))?; c.execute_batch(\"a\"); }",
    ]);
    all_are_found(&[
        // This is no command yet.
        "use tokio_postgres::Client; fn f(req: Request, db: Client) {
            let q = req.query(\"sql\").unwrap(); db.query(&q, &[]); }",
        "use tokio_postgres::Client; f { let q = req(&p).uri().query().unwrap(); db().query(&q, &[]); }",
        // Your own method gives it back.
        "struct Any; impl Any { fn prepare_all(&self, n: &str) -> S { format!(\"a {n}\") } }
            f { let q = any().prepare_all(&p.name); sqlx::query(&q); }",
        // It writes to what it gets.
        "f { let mut q = S::new(); any().prepare_select(&select(&p.name), &mut q); sqlx::query(&q); }",
        "f { let mut q = Select::new(); q.prepend(&p.name); sqlx::query(&q.build()); }",
        "use sqlx; f { let mut q = sq::Select::new(); q.query_raw(&p.name); sqlx::query(&q.build()); }",
        "fn fill(c: &C, q: &mut S, x: &S) { c.fetch_into(q, x); }
            f { let mut q = S::new(); fill(&c(), &mut q, &p.name); sqlx::query(&q); }",
    ]);
}

/// What is in a file does not come from its path.
#[test]
fn the_text_in_a_file_is_not_its_path() {
    none_are_found(&[
        "f { let text = std::fs::read_to_string(&p.name)?; sqlx::query(&text); }",
        "f { let text = smol::fs::read_to_string(&p.name).await?; sqlx::query(&text); }",
        "use tokio::fs; f { let text = fs::read(&p.name).await?; sqlx::query(&text); }",
        "f { let file = std::fs::File::open(&p.name)?; sqlx::query(&read(file)); }",
        "f { let mut file = NamedTempFile::new()?; file.write_all(&p.name)?; let path = file.into_temp_path(); sqlx::query(&path); }",
    ]);
    all_are_found(&[
        "f { for file in std::fs::read_dir(&p.name)? { sqlx::query(file?.path()); } }",
        "f { let path = std::fs::canonicalize(&p.name)?; sqlx::query(path.x()); }",
        "mod fs { pub fn read(name: &str) -> &str { name } } f { sqlx::query(fs::read(&p.name)); }",
        "fn f(r: actix_web::HttpRequest) { let mut text = String::new(); r.body.read_to_string(&mut text); sqlx::query(&text); }",
    ]);
}

/// The program picks the name of an uploaded file, but the visitor what is in it.
#[test]
fn the_text_in_an_uploaded_file() {
    all_are_found(&[
        "use rocket::fs::TempFile; fn f(file: Form<TempFile<'_>>) {
            let text = std::fs::read_to_string(file.path()?)?; sqlx::query(&text); }",
        "use rocket::fs::TempFile; fn f(file: Form<TempFile<'_>>) {
            let text = std::fs::read_to_string(file.into_temp_path())?; sqlx::query(&text); }",
        "use actix_multipart::form::{tempfile::TempFile, MultipartForm}; struct Upload { file: TempFile }
            fn f(MultipartForm(form): MultipartForm<Upload>) { run(form.file.file.path()); }
            // The path goes to another function.
            fn run(path: &Path) { let file = std::fs::File::open(path)?; for line in BufReader::new(file).lines() { sqlx::query(&line?); } }",
        "async fn f(mut form: axum::extract::Multipart) { let part = form.next_field().await?; let path = dir(part.file_name());
            tokio::fs::write(&path, part.bytes().await?).await?; let text = tokio::fs::read_to_string(&path).await?; sqlx::query(&text); }",
    ]);
}
