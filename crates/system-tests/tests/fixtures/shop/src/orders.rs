use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;

use crate::auth::{User, may_change};
use crate::db::{Order, Shop};

type Answer = Result<String, StatusCode>;

fn failed(_: sqlx::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

/// The order, if this is somebody who may change it.
async fn own_order(shop: &Shop, user: &User, id: i64) -> Result<Order, StatusCode> {
    let order = shop.order(id).await.map_err(failed)?;
    may_change(user, &order)?;
    Ok(order)
}

pub async fn show(State(shop): State<Arc<Shop>>, user: User, Path(id): Path<i64>) -> Answer {
    let order = own_order(&shop, &user, id).await?;
    Ok(format!("order {}", order.id))
}

pub async fn create(_: State<Arc<Shop>>, user: User) -> Answer {
    Ok(format!("a new order of {}", user.id))
}

pub async fn remove(State(shop): State<Arc<Shop>>, Path(id): Path<i64>) -> Answer {
    shop.delete_order(id).await.map_err(failed)?; // expect: delete-needs-check
    Ok("gone".to_owned())
}

pub async fn refund(State(shop): State<Arc<Shop>>, user: User, Path(id): Path<i64>) -> Answer {
    let order = own_order(&shop, &user, id).await?;
    shop.delete_order(order.id).await.map_err(failed)?;
    Ok("money back".to_owned())
}

/// Orders that are paid stay, unless an admin deletes them.
pub async fn tidy(shop: &Shop, user: &User, order: Order, is_paid: bool) -> Answer {
    if is_paid && !user.is_admin {
        may_change(user, &order)?;
    }
    shop.delete_order(order.id).await.map_err(failed)?; // expect: delete-needs-check
    Ok("tidy".to_owned())
}
