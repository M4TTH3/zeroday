use axum::extract::Query;

cfg_if::cfg_if! {
    if #[cfg(unix)] {
        use sqlx::query as run;

        pub fn find(
            Query(p): Query<Params>, // route: sql-injection
        ) {
            run(&p.name); // expect: sql-injection
        }
    } else {
        pub fn find(
            Query(p): Query<Params>, // route: sql-injection
        ) {
            sqlx::query(&p.name); // expect: sql-injection
        }
    }
}

pub fn sort(
    Query(p): Query<Params>, // route: sql-injection
) {
    let order;
    cfg_if::cfg_if! {
        if #[cfg(unix)] { order = p.order; } else { order = "name"; } // route: sql-injection
    }
    sqlx::query(order); // expect: sql-injection
}
