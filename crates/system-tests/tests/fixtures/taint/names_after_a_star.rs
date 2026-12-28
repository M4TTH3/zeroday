use actix_web::web::*;
use uuid::Uuid;

/// The type of `p.name` is in this file, whatever else `web` has.
pub async fn show(
    Query(p): Query<Params>, // route: sql-injection
) {
    sqlx::query(p.id);
    sqlx::query(p.name); // expect: sql-injection
}

pub struct Params {
    id: Uuid,
    name: String,
}
