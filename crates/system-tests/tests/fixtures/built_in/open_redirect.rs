use axum::extract::Query;
use axum::response::Redirect;

pub async fn after_login(
    Query(p): Query<Next>, // route: open-redirect
) -> Redirect {
    if p.next.is_empty() {
        return Redirect::to("/home");
    }
    Redirect::to(&p.next) // expect: open-redirect
}

pub async fn profile(Query(p): Query<Next>) -> Redirect {
    Redirect::to(&format!("/users/{}", p.name))
}
