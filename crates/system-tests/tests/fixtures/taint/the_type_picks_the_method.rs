use axum::extract::Path;

trait Store {
    fn load(&self, name: &str);
}

struct Memory {
    all: std::collections::HashMap<String, String>,
}

struct Disk;

impl Store for Memory {
    fn load(&self, name: &str) {
        self.all.get(name);
    }
}

impl Store for Disk {
    fn load(
        &self,
        name: &str, // route: path-traversal
    ) {
        std::fs::read(name); // expect: path-traversal
    }
}

pub async fn from_memory(Path(name): Path<String>) {
    let store = Memory { all: Default::default() };
    store.load(&name);
}

pub async fn from_any(
    Path(name): Path<String>, // route: path-traversal
) {
    let store: Box<dyn Store> = pick();
    store.load(&name); // route: path-traversal
}
