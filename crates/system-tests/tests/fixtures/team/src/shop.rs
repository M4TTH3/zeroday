use std::sync::Mutex;

use axum::extract::{Path, Query};
use axum::middleware::from_fn;
use axum::routing::{get, post};
use axum::{Extension, Router};

use crate::auth::{self, User};
use crate::{audit, page, store};

static SEEN: Mutex<Vec<u64>> = Mutex::new(Vec::new());

#[derive(serde::Deserialize)]
struct Page {
    count: usize,
}

async fn send(id: u64) {
    println!("{id}");
}

async fn list(Query(page): Query<Page>) -> String {
    let all = store::list_orders(page.count); // expect: small-pages
    all.len().to_string()
}

async fn show(Extension(user): Extension<User>, Path(id): Path<u64>) -> String {
    println!("{} looks at it", user.id);
    page::show_order(store::find_order(id)) // expect: only-the-owner
}

async fn remove(Extension(user): Extension<User>, Path(id): Path<u64>) -> Result<(), String> {
    auth::may_delete(&user)?;
    store::delete(id)?;
    if id == 0 {
        return Ok(()); // expect: ask-before-delete
    }
    audit::write("delete");
    Ok(())
}

async fn seen(Path(id): Path<u64>) {
    let mut seen = SEEN.lock().unwrap();
    seen.push(id);
    send(id).await; // expect: no-wait-with-lock
}

async fn prices() -> String {
    std::fs::read_to_string("prices").unwrap() // expect: keep-async-fast
}

pub async fn run(listener: tokio::net::TcpListener) {
    let app = Router::new()
        .route("/orders", get(list))
        .route("/orders/{id}", get(show).delete(remove))
        .layer(from_fn(auth::require_login))
        .route("/seen/{id}", post(seen)) // expect: needs-login
        .route("/prices", get(prices));
    axum::serve(listener, app).await.unwrap();
}
