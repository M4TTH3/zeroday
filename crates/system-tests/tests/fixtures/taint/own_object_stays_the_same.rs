use axum::extract::{Query, State};
use std::sync::{Arc, Mutex};

pub struct Store {
    table: String,
    names: Mutex<Vec<String>>,
}

// No library can write to a field of our own `Store`.
pub async fn list(Query(p): Query<Params>, State(state): State<AppState>) {
    let store = state.store.clone();
    store.count_in_metrics(p.name);
    sqlx::query(&format!("SELECT * FROM {}", store.table)).execute(&state.db).await;
}

pub async fn list_shared(Query(p): Query<Params>, State(state): State<AppState>) {
    let names = state.names.clone();
    names.count_in_metrics(p.name);
    let name = names.lock().unwrap().pop().unwrap();
    sqlx::query(&format!("SELECT * FROM {name}")).execute(&state.db).await; // expect: sql-injection
}

#[derive(Clone)]
pub struct AppState {
    store: Arc<Store>,
    names: Arc<Mutex<Vec<String>>>,
    db: PgPool,
}
