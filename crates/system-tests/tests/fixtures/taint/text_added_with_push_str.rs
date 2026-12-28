use axum::Json;

pub async fn export(
    Json(filter): Json<Filter>, // route: sql-injection
    db: PgPool,
) {
    let mut q = String::from("SELECT * FROM orders");
    if let Some(city) = filter.city { // route: sql-injection
        q.push_str(" WHERE city = '");
        q.push_str(&city); // route: sql-injection
        q.push('\'');
    }
    sqlx::query(&q).execute(&db).await; // expect: sql-injection
}
