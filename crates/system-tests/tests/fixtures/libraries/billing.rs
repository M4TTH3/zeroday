use axum::extract::Query;
use billing::{Client, clean_url as clean};

async fn check(Query(url): Query<String>, client: Client) {
    client.fetch(&url).await; // expect: request-forgery, sends-data
}

async fn check_with_note(Query(note): Query<String>, client: Client) {
    client.fetch("https://example.com", &note).await;
}

async fn check_clean(Query(url): Query<String>, client: Client) {
    client.fetch(&clean(&url)).await;
}

async fn check_clean_with_reqwest(Query(url): Query<String>) {
    reqwest::get(&clean(&url)).await;
}

async fn save(Query(name): Query<String>) {
    sqlx::query(&clean(&name)); // expect: sql-injection
}

async fn pay_back(Query(amount): Query<String>, client: Client) {
    client.refund(&amount).await; // expect: spends-money
}
