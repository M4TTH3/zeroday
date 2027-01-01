use poem::listener::TcpListener;
use poem::{Route, Server, get, handler, post};

#[handler]
pub fn login() {}

#[handler]
fn load() {}

#[handler]
fn save(all: String) {
    sqlx::query(&format!("DELETE {all}")).execute(&db()); // expect: sql-injection
}

pub async fn run() {
    let app = Route::new()
        .at("/users", get(load).post(save)) // serves: GET /users [log]; POST /users [log]
        .nest("/api", Route::new().at("/one", load).around(login)) // serves: ANY /api/one [login, log] login
        .nest_no_strip("/", Route::new().at("/two", load)) // serves: ANY /two [log]
        .with(log);
    Server::new(TcpListener::bind("0.0.0.0:80")).run(app).await;
}
