use axum::extract::Query;

async fn load(Query(url): Query<String>, client: billing::Client) {
    client.fetch(&url).await;
    client.store(1);
    billing::quote(1);
    billing::sql!("{url}");
    find().get(&url).await;
    find().quote(&url).await;
    find().quote(&url).await;
}
