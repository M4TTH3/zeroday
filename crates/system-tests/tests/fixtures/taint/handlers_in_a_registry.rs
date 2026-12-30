use axum::extract::{Path, Query};
use std::collections::HashMap;

type Handler = Box<dyn Fn(&str) -> String + Send>;

pub struct Handlers {
    all: HashMap<String, Handler>,
}

impl Handlers {
    fn add(&mut self, name: &str, handler: Handler) {
        self.all.insert(name.to_owned(), handler);
    }
}

pub struct Hooks {
    all: Vec<Handler>,
    folder: String,
}

impl Hooks {
    fn add(&mut self, hook: Handler) {
        self.all.push(hook);
    }

    fn run(&self) {
        for hook in &self.all {
            hook(&self.folder);
        }
    }
}

// The first handler gives back the name. Adding the second one does not call the first.
pub async fn fill(Query(p): Query<Params>, handlers: &mut Handlers) {
    handlers.add("name", Box::new(move |_| p.name.clone()));
    handlers.add("delete", Box::new(|id| {
        std::fs::remove_file(id);
        String::new()
    }));
}

// These also have the data that they give to a hook.
pub async fn delete(
    Path(folder): Path<String>, // route: path-traversal
) {
    let mut hooks = Hooks { all: Vec::new(), folder }; // route: path-traversal
    hooks.add(Box::new(|folder| { // route: path-traversal
        std::fs::remove_dir_all(folder); // expect: path-traversal
        String::new()
    }));
    hooks.run();
}
