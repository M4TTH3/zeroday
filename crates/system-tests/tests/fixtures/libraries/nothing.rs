use axum::extract::Query;
use billing::Pool;

fn open() -> Pool {
    Pool::new()
}

async fn run(Query(name): Query<String>, pool: Pool) {
    pool.execute(&billing::quote(&name)).await;
    billing::connect().await;
    billing::find(billing::parse(&name)).execute(&open()).await;
}
