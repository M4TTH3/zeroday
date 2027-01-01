use salvo::prelude::*;

#[handler]
pub async fn login() {}

#[handler]
async fn load() {}

#[endpoint]
async fn save(all: String) {
    sqlx::query(&format!("DELETE {all}")).execute(&db()).await; // expect: sql-injection
}

pub async fn run(acceptor: TcpListener) {
    let router = Router::with_path("api")
        .hoop_when(log, is_noisy)
        .push(Router::with_path("users").get(load).post(save)) // serves: GET /api/users [all, ?log]; POST /api/users [all, ?log]
        .push(Router::with_hoop(login).path("keys/{id}").delete(load)) // serves: DELETE /api/keys/{id} [login, all, ?log] login
        .append(&mut vec![Router::with_path("one").goal(load)]) // serves: ANY /api/one [all, ?log]
        .push(Router::with_path("all").handle(load)) // serves: ANY /api/all [all, ?log]
        .unshift(Router::with_path("two").put(load)); // serves: PUT /api/two [all, ?log]
    Server::new(acceptor).serve(Service::new(router).hoop(all)).await;
}
