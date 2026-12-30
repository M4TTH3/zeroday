use axum::extract::{FromRequestParts, Request};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;

pub struct User {
    pub id: i64,
    pub is_admin: bool,
}

impl<S: Send + Sync> FromRequestParts<S> for User {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let session = parts.headers.get("session").ok_or(StatusCode::UNAUTHORIZED)?;
        crate::db::session(session).await.ok_or(StatusCode::UNAUTHORIZED)
    }
}

pub async fn require_admin(user: User, request: Request, next: Next) -> Result<Response, StatusCode> {
    if !user.is_admin {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(next.run(request).await)
}

/// An error if the order is of somebody else.
pub fn may_change(user: &User, order: &crate::db::Order) -> Result<(), StatusCode> {
    match order.customer == user.id {
        true => Ok(()),
        false => Err(StatusCode::FORBIDDEN),
    }
}
