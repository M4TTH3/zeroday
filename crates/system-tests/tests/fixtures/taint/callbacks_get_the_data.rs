use actix_web::HttpRequest;

/// The data starts in here, and whatever this runs gets it.
fn each_filter(
    req: HttpRequest, // route: sql-injection
    run: impl Fn(u64, &str),
) {
    for part in req.query_string().split('&') { // route: sql-injection
        run(req.id(), part); // route: sql-injection
    }
}

pub fn list(queue: Queue) {
    each_filter(queue.next(), |number, part| { // route: sql-injection
        sqlx::query(&format!("SELECT * FROM users LIMIT {number}"));
        sqlx::query(&format!("SELECT * FROM users WHERE {part}")); // expect: sql-injection
    });
}
