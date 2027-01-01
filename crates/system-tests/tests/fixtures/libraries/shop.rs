use axum::extract::Query;

mod text {
    pub fn count(text: &str) -> String {
        format!("{text} has {} letters", text.len())
    }

    pub fn refill(text: &mut String) {
        text.push_str("more");
    }

    pub fn trim(text: &str) -> String {
        text.trim().to_owned()
    }
}

async fn load(Query(name): Query<String>) {
    sqlx::query(&text::trim(&name)); // expect: sql-injection
}

async fn load_by_length(Query(name): Query<String>) {
    sqlx::query(&text::count(&name));
}

async fn load_more(Query(mut name): Query<String>) {
    text::refill(&mut name);
    sqlx::query(&name);
}

async fn check(Query(url): Query<String>) {
    ureq::get(&url); // expect: request-forgery
}

async fn check_fast(Query(url): Query<String>) {
    ureq::head(&url);
}
