use axum::extract::Query;

pub async fn safe(Query(p): Query<Params>, db: PgPool) {
    sqlx::query(&load(&p.name, true)).execute(&db).await; // expect: sql-normal
}

pub async fn risky(Query(p): Query<Params>, db: PgPool) {
    sqlx::query(&load(&p.name, false)).execute(&db).await; // expect: sql-normal, sql-precise
}

fn load(name: &str, strict: bool) -> String {
    let name = if strict { escape(name) } else { name.to_string() };
    format!("SELECT * FROM users WHERE name = '{name}'")
}
