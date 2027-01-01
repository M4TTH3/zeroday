use axum::extract::Query;
use sqlx::PgPool;

macro_rules! answer {
    ($text:expr) => {
        return $text
    };
}

macro_rules! need {
    ($text:expr) => {
        if $text.is_empty() {
            return String::from("SELECT 1");
        }
    };
}

fn words(p: Params) -> String {
    if p.is_new {
        answer!(p.words);
    }
    String::new()
}

pub async fn find(Query(p): Query<Params>, db: PgPool) {
    sqlx::query(&words(p)).execute(&db).await; // expect: sql-injection
}

// This one only looks at the words, and gives back something else.
fn count(p: Params) -> String {
    need!(p.words);
    String::from("SELECT 2")
}

pub async fn count_all(Query(p): Query<Params>, db: PgPool) {
    sqlx::query(&count(p)).execute(&db).await;
}
