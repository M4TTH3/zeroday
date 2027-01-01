use axum::extract::Query;

mod text {
    pub fn quote(text: &str) -> String {
        text.to_owned()
    }
}

pub use text::quote;

async fn load(Query(name): Query<String>) {
    sqlx::query(&quote(&name));
}
