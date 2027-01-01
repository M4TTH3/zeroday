use axum::extract::{Query, State};
use billing::{Client, Fetch};
use std::sync::Arc;

struct App {
    client: Arc<Client>,
}

async fn of_a_trait(Query(url): Query<String>, client: Client) {
    client.fetch(&url).await; // expect: request-forgery
}

async fn in_an_arc(Query(url): Query<String>, State(app): State<Arc<App>>) {
    app.client.fetch(&url).await; // expect: request-forgery
}

async fn of_nobody_knows_what(Query(url): Query<String>) {
    let client = billing::connect().await?;
    client.fetch(&url).await; // expect: request-forgery
}

async fn of_a_parameter<C: Fetch>(Query(url): Query<String>, client: C) {
    client.fetch(&url).await; // expect: request-forgery
}

async fn by_its_trait<C: Fetch>(Query(url): Query<String>, client: C) {
    C::fetch(&client, &url).await; // expect: request-forgery
}

/// This file has the trait, and nobody knows whether the library adds it to this type.
async fn of_another_library(Query(url): Query<String>, client: other::Client) {
    client.fetch(&url).await; // expect: request-forgery
}

mod without_the_trait {
    use axum::extract::Query;

    async fn of_another_library(Query(url): Query<String>, client: other::Client) {
        client.fetch(&url).await;
    }
}
