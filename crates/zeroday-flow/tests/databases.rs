//! Checks which values are a connection to a database, and what those do.

mod support;

use support::{all_are_found, look, none_are_found};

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
        "f { let size = tokio::fs::File::metadata(&p.file).await?; sqlx::query(&size.x()); }",
        "f { let all = std::fs::File::read_exact_at(&p.file, 1); sqlx::query(&all); }",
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

/// What you search for is not what you find.
#[test]
fn a_row_is_not_what_you_searched_for() {
    let read = |code: &str| {
        let files = zeroday_flow::Taint::new()
            .source(zeroday_flow::web_request_params())
            .sink(zeroday_flow::call("std::fs::read").arg(0));
        look(&files, code).routes.len()
    };
    for (code, count) in [
        (
            "fn f(Path(id): Path<String>, c: rusqlite::Connection) {
                let row = c.query_row(SQL, [&id], |row| row.get(0)).unwrap(); std::fs::read(row); }",
            0,
        ),
        // With a function of your own, and one that is in the library.
        (
            "fn f(Path(id): Path<String>, c: rusqlite::Connection) {
                let row = c.query_row(SQL, [&id], bot).optional()?; std::fs::read(row.path); }
            fn bot(row: &rusqlite::Row) -> rusqlite::Result<Bot> { Ok(Bot { path: row.get(0)? }) }",
            0,
        ),
        (
            "fn f(Path(id): Path<String>, c: rusqlite::Connection) {
                let mut all = c.prepare(SQL)?; let all = all.query_map([&id], |row| row.get(0))?;
                for path in all { std::fs::read(path?); } }",
            0,
        ),
        // The closure can also give what you searched for.
        (
            "fn f(Path(id): Path<String>, c: rusqlite::Connection) {
                let row = c.query_row(SQL, [&id], |row| Ok(format!(\"{id}{}\", row.get(0)?))).unwrap();
                std::fs::read(row); }",
            1,
        ),
        // Nobody knows what this does.
        (
            "fn f(Path(id): Path<String>, c: Db) { std::fs::read(c.query_row(SQL, &id)); }
            struct Db; impl Db { fn query_row(&self, sql: &str, id: &str) -> String { id.to_owned() } }",
            1,
        ),
        (
            "fn f(Path(id): Path<String>, c: Db) { std::fs::read(c.query_row(&id, |row| row.to_owned())); }
            struct Db; impl Db { fn query_row(&self, id: &str, f: impl Fn(&str) -> String) -> String { f(id) } }",
            1,
        ),
        (
            "async fn f(Path(id): Path<String>, c: tokio_postgres::Client) {
                let row = c.query_one(SQL, &[&id]).await?; let path: String = row.get(0); std::fs::read(path); }",
            0,
        ),
        (
            "async fn f(Path(id): Path<String>, c: mongodb::Collection<Bot>) {
                let row = c.find_one(doc! { \"id\": id }).await??; std::fs::read(row.path); }",
            0,
        ),
        (
            "async fn f(Path(id): Path<String>, mut c: Conn) {
                let path: String = redis::cmd(\"GET\").arg(&id).query_async(&mut c).await?; std::fs::read(path); }",
            0,
        ),
        // These give what they have just written.
        (
            "const SQL: &str = \"insert into bots (path) values (?1) returning path\";
            fn f(Path(id): Path<String>, c: rusqlite::Connection) {
                let row = c.query_row(SQL, [&id], |row| row.get(0)).unwrap(); std::fs::read(row); }",
            1,
        ),
        (
            "async fn f(Path(id): Path<String>, c: tokio_postgres::Client) {
                let row = c.query_one(\"UPDATE bots SET path = $1 RETURNING path\", &[&id]).await?;
                let path: String = row.get(0); std::fs::read(path); }",
            1,
        ),
        (
            "async fn f(Path(id): Path<String>, c: tokio_postgres::Client) {
                let add = c.prepare(\"INSERT INTO bots (path) VALUES ($1) RETURNING path\").await?;
                let row = c.query_one(&add, &[&id]).await?; let path: String = row.get(0); std::fs::read(path); }",
            1,
        ),
        (
            "use rusqlite::params; fn f(Path(id): Path<String>, all: Store) {
                let mut add = all.prepare(\"INSERT INTO bots (path) VALUES (?1) RETURNING path\")?;
                let mut rows = add.query(params![id])?; std::fs::read(rows.next()??.get(0)?); }",
            1,
        ),
        (
            "async fn f(Path(id): Path<String>, c: mongodb::Collection<Bot>) {
                let new = doc! { \"$set\": { \"path\": id } };
                let row = c.find_one_and_update(FIRST, new).return_document(After).await??; std::fs::read(row.path); }",
            1,
        ),
        // Nobody knows what `all` is, but `params!` is only for databases.
        (
            "use rusqlite::params; fn f(Path(id): Path<String>, all: Store) {
                let mut rows = all.query(params![id])?; std::fs::read(rows.next()??.get(0)?); }",
            0,
        ),
        (
            "macro_rules! params { ($a:expr) => { $a } }
            fn f(Path(id): Path<String>, all: Store) { std::fs::read(all.query(params![id])?); }",
            1,
        ),
        // A client for something else.
        (
            "async fn f(Path(id): Path<String>, c: other::Client) { std::fs::read(c.query(&id).await?); }",
            1,
        ),
    ] {
        assert_eq!(read(code), count, "{code}");
    }
}

/// The same query without a method. It does not change the connection.
#[test]
fn a_query_that_a_function_runs() {
    let run = "trait Run { fn execute(self, conn: &mut Conn) -> Row; }
        impl<Q> Run for Q { fn execute(self, conn: &mut Conn) -> Row { diesel_async::RunQueryDsl::get_result(self, conn.pg()) } }";
    none_are_found(&[
        &format!(
            "{run} f {{ let mut conn = open(); diesel::update(users).filter(p.id).execute(&mut conn); sqlx::query(conn); }}"
        ),
        "f { let mut conn = open(); diesel::RunQueryDsl::execute(diesel::update(users).filter(p.id), &mut conn); sqlx::query(conn); }",
    ]);
    all_are_found(&[
        // This gives back what it wrote.
        "f { let mut conn = open(); let row = diesel::RunQueryDsl::get_result(diesel::insert_into(users).values(p.id), &mut conn); sqlx::query(row); }",
        // It is your own, or of somebody else.
        "f { let mut conn = open(); other::RunQueryDsl::execute(p.id, &mut conn); sqlx::query(conn); }",
        "mod own { pub struct RunQueryDsl; impl RunQueryDsl { pub fn execute(q: String, conn: &mut String) { conn.push_str(&q); } } }
        f { let mut conn = open(); own::RunQueryDsl::execute(p.id, &mut conn); sqlx::query(conn); }",
    ]);
}

/// A connection has no SQL in it, whatever it was made from.
#[test]
fn a_connection_from_a_pool() {
    let code = |ty: &str| {
        format!(
            "use diesel_async::pooled_connection::deadpool::Object; type Conn = Object<AsyncPgConnection>;
            fn save(conn: {ty}) {{ sqlx::query(conn); }}
            f {{ let mut conn = open(p.id); save(conn); }}"
        )
    };
    none_are_found(&[&code("&mut Conn"), &code("Object<AsyncPgConnection>")]);
    all_are_found(&[
        &code("&mut Other"),
        // It is your own.
        "mod deadpool { pub struct Object(pub String); } fn save(conn: deadpool::Object) { sqlx::query(conn.0); }
        f { save(open(p.id)); }",
        // The pool lends out your own `Worker`, which can hold anything.
        "use deadpool::managed::Object; struct Manager; struct Worker { sql: String }
        fn save(worker: &Object<Manager>) { sqlx::query(&worker.sql); }
        f { let mut worker = open(); worker.sql = p.id; save(&worker); }",
    ]);
}
