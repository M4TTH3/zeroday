use axum::extract::{Query, State};
use std::sync::{Arc, RwLock};

pub struct App {
    folder: String,
    last: RwLock<String>,
}

impl App {
    fn save_last(&self, name: &str) { // route: path-traversal
        *self.last.write().unwrap() = name.to_owned(); // route: path-traversal
    }
}

// The name only goes to `last`, so the folder is still ours.
pub async fn save(Query(p): Query<Params>, State(app): State<Arc<App>>) {
    app.save_last(&p.name);
    std::fs::read(app.folder.clone());
}

pub async fn load(
    Query(p): Query<Params>, // route: path-traversal
    State(app): State<Arc<App>>,
) {
    app.save_last(&p.name); // route: path-traversal
    std::fs::read(app.last.read().unwrap().clone()); // expect: path-traversal
}
