use std::path::PathBuf;

use rocket::{Build, Rocket, State, catchers, get, launch, post, route, routes};

pub struct User;

#[get("/users/<name>?<sort>")]
fn load(name: &str, sort: &str) {
    sqlx::query(&format!("SELECT {name}")).execute(&db()); // expect: sql-injection
    std::fs::remove_file(name); // expect: path-traversal
    sqlx::query(&format!("SELECT {sort}")).execute(&db()); // expect: sql-injection
}

#[post("/users", data = "<all>")]
fn save(all: String, _: User) {
    sqlx::query(&format!("DELETE {all}")).execute(&db()); // expect: sql-injection
}

#[route(PUT, uri = "/files/<path..>")]
fn upload(path: PathBuf, table: &State<String>) {
    sqlx::query(&format!("DELETE {path:?}")).execute(&db()); // expect: sql-injection
    // Rocket lets no `..` in here.
    std::fs::remove_file(path);
    sqlx::query(&format!("DELETE {table}")).execute(&db());
}

#[launch]
fn start() -> Rocket<Build> {
    rocket::build()
        .mount("/api", routes![load, save]) // serves: GET /api/users/<name> [log]; POST /api/users [log] User
        .mount(uri!("/v2"), routes![load]) // serves: GET /v2/users/<name> [log]
        .mount("/", openapi_get_routes![upload]) // serves: PUT /files/<path..> [log]
        .register("/", catchers![])
        .attach(log)
}
