use axum::extract::Query;

/// Only the test below calls this.
pub fn search(name: &str) {
    sqlx::query(name);
}

pub fn sort(
    Query(p): Query<Params>, // route: sql-injection
) {
    order_by(&p.sort); // route: sql-injection
}

fn order_by(
    column: &str, // route: sql-injection
) {
    sqlx::query(column); // expect: sql-injection
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_somebody() {
        let handler = |Query(p): Query<Params>| search(&p.name);
        handler(example());
    }
}
