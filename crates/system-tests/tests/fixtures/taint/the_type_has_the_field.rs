use axum::extract::Path;

trait Driver {
    fn create(&self);
}

struct Controller<'a, D> {
    label: &'a str,
    driver: D,
}

impl<D: Driver> Controller<'_, D> {
    fn run(
        &self, // route: path-traversal
    ) {
        self.driver.create(); // route: path-traversal
    }
}

struct Table {
    description: String,
}

impl Driver for Table {
    fn create(&self) {
        println!("{}", self.description);
    }
}

struct Bucket {
    folder: String,
}

impl Driver for Bucket {
    fn create(
        &self, // route: path-traversal
    ) {
        std::fs::create_dir(&self.folder); // expect: path-traversal
    }
}

/// Only a `Bucket` has a folder, so nothing happens to this name.
pub async fn new_table(Path(name): Path<String>) {
    let driver = Table { description: name };
    Controller { label: "new", driver }.run();
}

pub async fn new_bucket(
    Path(name): Path<String>, // route: path-traversal
) {
    let driver = Bucket { folder: name }; // route: path-traversal
    Controller { label: "new", driver }.run(); // route: path-traversal
}
