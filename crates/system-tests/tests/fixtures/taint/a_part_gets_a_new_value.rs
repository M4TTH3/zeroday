use axum::extract::Query;
use sqlx::PgPool;

struct Filter {
    column: String,
    order: String,
}

pub async fn of_a_pair(Query(p): Query<Params>, db: PgPool) {
    let mut pair = (p.column, 1);
    pair.0 = "title".to_owned();
    sqlx::query(&pair.0).execute(&db).await;
}

pub async fn of_the_other_one(Query(p): Query<Params>, db: PgPool) {
    let mut pair = (p.column, String::new());
    pair.1 = "title".to_owned();
    sqlx::query(&pair.0).execute(&db).await; // expect: sql-injection
}

// Nobody knows which of them gets a new column.
pub async fn of_one_in_a_list(Query(p): Query<Params>, db: PgPool) {
    let mut filters = vec![Filter { column: p.column, order: String::new() }];
    filters[p.number].column = "title".to_owned();
    sqlx::query(&filters[0].column).execute(&db).await; // expect: sql-injection
}

pub async fn with_a_cast(Query(p): Query<Params>, db: PgPool) {
    let mut sql = String::new();
    let out = &mut sql as &mut String;
    append(out, &p.column);
    sqlx::query(&sql).execute(&db).await; // expect: sql-injection
}

pub async fn with_ref_mut(Query(p): Query<Params>, db: PgPool) {
    let mut filter = Filter { column: String::new(), order: String::new() };
    let Filter { ref mut column, .. } = filter;
    column.push_str(&p.column);
    sqlx::query(&filter.column).execute(&db).await; // expect: sql-injection
    sqlx::query(&filter.order).execute(&db).await;
}

pub async fn through_a_method(Query(p): Query<Params>) {
    let mut request = hyper::Request::new(());
    *request.uri_mut() = p.address.parse().unwrap(); // expect: request-forgery
    hyper::Client::new().request(request).await;
}

pub async fn for_any_writer(Query(p): Query<Params>, db: PgPool) {
    let mut sql = Vec::new();
    write_to(&mut sql, &p.column);
    sqlx::query(std::str::from_utf8(&sql).unwrap()).execute(&db).await; // expect: sql-injection
}

fn append(out: &mut String, text: &str) {
    out.push_str(text);
}

fn write_to(mut out: impl std::io::Write, text: &str) {
    out.write_all(text.as_bytes()).unwrap();
}

// Rust reads the first `column` before the block changes it.
pub async fn after_it_was_read(Query(p): Query<Params>, db: PgPool) {
    let mut column = p.column;
    let all = [column, { column = String::new(); "id".to_owned() }];
    sqlx::query(&all[0]).execute(&db).await; // expect: sql-injection
}

pub async fn before_it_was_read(Query(p): Query<Params>, db: PgPool) {
    let mut column = String::new();
    let all = [column, { column = p.column; "id".to_owned() }];
    sqlx::query(&all[0]).execute(&db).await;
}
