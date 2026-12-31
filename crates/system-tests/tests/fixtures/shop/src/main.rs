use std::sync::Arc;

use axum::routing::{delete, get, post};
use axum::{Router, middleware};

mod auth;
mod db;
mod labels;
mod orders;
mod stock;
#[cfg(windows)]
mod tray;
mod vouchers;

fn admin() -> Router<Arc<db::Shop>> {
    Router::new()
        .route("/refund/{id}", post(orders::refund))
        .route_layer(middleware::from_fn(auth::require_admin))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let app = Router::new()
        .route("/orders/{id}", get(orders::show).delete(orders::remove)) // expect: change-needs-login
        .route("/orders", post(orders::create))
        .route("/stock/{id}", post(stock::order_more)) // expect: change-needs-login
        .nest("/admin", admin())
        .with_state(Arc::new(db::Shop::open()?));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    axum::serve(listener, app).await?;
    Ok(())
}
