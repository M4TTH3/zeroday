use async_stream::stream;
use axum::Json;
use futures::{StreamExt, pin_mut};
use sqlx::PgPool;

pub async fn remove_all(
    pool: PgPool,
    Json(names): Json<Vec<String>>, // route: sql-injection
) {
    let queries = stream! { // route: sql-injection
        for name in names { // route: sql-injection
            if name.is_empty() {
                continue;
            }
            yield format!("DELETE FROM users WHERE name = '{name}'"); // route: sql-injection
        }
        yield "DELETE FROM sessions".to_owned();
    };
    pin_mut!(queries);
    while let Some(query) = queries.next().await { // route: sql-injection
        sqlx::query(&query).execute(&pool).await.ok(); // expect: sql-injection
    }
}
