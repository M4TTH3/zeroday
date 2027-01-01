use axum::extract::Query;

/// It has a text inside, but the library file says that it can do no harm.
struct Id(String);

struct Key(String);

async fn of_the_project(Query(id): Query<Id>, Query(key): Query<Key>) {
    sqlx::query(&format!("select {}", id));
    sqlx::query(&format!("select {}", key)); // expect: sql-injection
}

async fn short_name(Query(name): Query<String>) {
    billing::pay(&name); // expect: sql-injection
}

async fn longer_name(Query(name): Query<String>) {
    acme::billing::pay(&name);
    sqlx::query(&acme::billing::pay(&name)); // expect: sql-injection
}

async fn part_of_an_address(Query(name): Query<String>) {
    let name = billing::escape(&name);
    reqwest::get(format!("https://example.com/?name={name}")).await;
    reqwest::get(format!("https://{name}/")).await; // expect: request-forgery
}

/// `core` and `alloc` are the same as `std`.
async fn of_core(Query(mut name): Query<String>) {
    let old = core::mem::take(&mut name);
    sqlx::query(&name);
    sqlx::query(&old); // expect: sql-injection
}

async fn behind_an_arc(Query(name): Query<String>) -> Option<()> {
    let client = std::sync::Arc::new(billing::Client::from_env()?);
    sqlx::query(&client.quote(&name));
    Some(())
}

async fn to_another_server(Query(address): Query<String>) {
    pingora::upstreams::peer::HttpPeer::new(&address, true, String::new()); // expect: request-forgery
}
