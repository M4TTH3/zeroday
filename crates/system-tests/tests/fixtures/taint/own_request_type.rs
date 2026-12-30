use axum::extract::{FromRequestParts, State};
use sqlx::PgPool;

pub struct Page {
    sort: String,
}

impl<S> FromRequestParts<S> for Page {
    async fn from_request_parts(
        parts: &mut Parts, // route: sql-injection
        _: &S,
    ) -> Result<Self, Error> {
        parse(parts.uri.query()) // route: sql-injection
    }
}

pub async fn list(
    page: Page, // route: sql-injection
    State(db): State<PgPool>,
) {
    let q = format!("SELECT * FROM posts ORDER BY {}", page.sort); // route: sql-injection
    sqlx::query(&q).fetch_all(&db).await; // expect: sql-injection
}
