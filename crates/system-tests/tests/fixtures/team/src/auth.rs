use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;

pub struct User {
    pub id: u64,
}

pub fn may_delete(user: &User) -> Result<(), String> {
    match user.id {
        1 => Ok(()),
        _ => Err("only the boss deletes".to_owned()),
    }
}

pub async fn require_login(request: Request, next: Next) -> Response {
    next.run(request).await
}
