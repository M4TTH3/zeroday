use axum::extract::Query;
use sqlx::PgPool;
use std::ops::Deref;

const COLUMNS: [&str; 2] = ["id", "title"];

mod search {
    /// Not the one of Rust. Here, the error has the column.
    pub enum Result {
        Ok(String),
        Err(String),
    }
}

fn find(name: &str) -> search::Result {
    match COLUMNS.contains(&name) {
        true => search::Result::Ok(String::new()),
        false => search::Result::Err(name.to_owned()),
    }
}

pub async fn own_error(Query(p): Query<Params>, db: PgPool) {
    if let search::Result::Err(name) = find(&p.column) {
        sqlx::query(&name).execute(&db).await; // expect: sql-injection
    }
}

fn known(name: &str) -> Option<&str> {
    if COLUMNS.contains(&name) { Option::Some(name) } else { Option::None }
}

pub async fn with_the_long_name(Query(p): Query<Params>, db: PgPool) {
    if known(&p.column).is_some() {
        sqlx::query(&p.column).execute(&db).await;
    }
}

struct User {
    name: String,
}

struct Session {
    user: User,
    name: String,
}

impl Deref for Session {
    type Target = User;
    fn deref(&self) -> &User {
        &self.user
    }
}

// The type says that this is the name of the user, and not that of the session.
pub async fn of_the_type_inside(Query(p): Query<Params>, db: PgPool) {
    let session = Session { user: User { name: p.name }, name: String::new() };
    let User { name }: &User = &session;
    sqlx::query(name).execute(&db).await; // expect: sql-injection
}

pub async fn a_closure_in_a_box(Query(p): Query<Params>, db: PgPool) {
    let same = Box::new(|name: String| name);
    sqlx::query(&same(p.name)).execute(&db).await; // expect: sql-injection
    let none = Box::new(|name: String| String::new());
    sqlx::query(&none(p.column)).execute(&db).await;
}

pub async fn a_closure_for_then(Query(p): Query<Params>, db: PgPool) {
    let name = p.is_admin.then(|| p.name);
    sqlx::query(&name.unwrap()).execute(&db).await; // expect: sql-injection
}

pub async fn a_closure_for_a_closure(Query(p): Query<Params>, db: PgPool) {
    let keep = |load: Box<dyn Fn() -> String>| load;
    let load = keep(Box::new(move || p.name.clone()));
    sqlx::query(&load()).execute(&db).await; // expect: sql-injection
}
