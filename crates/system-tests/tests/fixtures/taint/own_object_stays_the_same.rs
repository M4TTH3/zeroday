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

// The library only gets a copy of the number, and cannot change the rest.
pub async fn list_some(Query(p): Query<Params>, State(state): State<AppState>) {
    let store = &state.store;
    let page: Page = store.first_page();
    metrics::count(page.size, p.name);
    sqlx::query(&format!("SELECT * FROM {}", store.table)).execute(&state.db).await;
}

pub struct Page {
    size: u64,
    store: Arc<Store>,
}

// A parser knows this trait, so it can call `text` with anything that it reads.
#[derive(Clone)]
pub struct Names {
    all: Arc<Mutex<String>>,
}

impl Names {
    fn new() -> Self {
        Names { all: Arc::default() }
    }
}

impl html_parser::Visitor for Names {
    fn text(&self, text: &str) {
        self.all.lock().unwrap().push_str(text);
    }
}

pub async fn list_parsed(Query(p): Query<Params>, State(state): State<AppState>) {
    let names = Names::new();
    html_parser::read(&p.html, names.clone());
    let name = names.all.lock().unwrap().clone();
    sqlx::query(&format!("SELECT * FROM {name}")).execute(&state.db).await; // expect: sql-injection
}
