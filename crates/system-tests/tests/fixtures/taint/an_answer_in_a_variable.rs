use axum::extract::Query;
use sqlx::PgPool;

const COLUMNS: [&str; 2] = ["id", "title"];

fn is_known(name: &str) -> bool {
    COLUMNS.contains(&name)
}

pub async fn that_stays(Query(p): Query<Params>, db: PgPool) {
    let ok = is_known(&p.column);
    if ok {
        sqlx::query(&p.column).execute(&db).await;
    }
}

pub async fn that_changes(Query(p): Query<Params>, db: PgPool) {
    let mut ok = is_known(&p.column);
    ok |= p.is_admin;
    if ok {
        sqlx::query(&p.column).execute(&db).await; // expect: sql-injection
    }
}

pub async fn of_something_that_changes(Query(mut p): Query<Params>, db: PgPool) {
    let ok = is_known(&p.column);
    p.column.push_str(&p.order);
    if ok {
        sqlx::query(&p.column).execute(&db).await; // expect: sql-injection
    }
}

pub async fn of_an_item_that_changes(Query(mut p): Query<Params>, db: PgPool) {
    for name in p.columns.iter_mut() {
        let ok = is_known(name);
        add_order(name);
        if ok {
            sqlx::query(name).execute(&db).await; // expect: sql-injection
        }
    }
}

fn add_order(name: &mut String) {
    name.push_str(" DESC");
}

// With this feature, nobody asks.
pub async fn in_most_builds(Query(p): Query<Params>, db: PgPool) {
    #[cfg(feature = "trust")]
    let ok = true;
    #[cfg(not(feature = "trust"))]
    let ok = is_known(&p.column);
    if ok {
        sqlx::query(&p.column).execute(&db).await; // expect: sql-injection
    }
}

pub async fn in_a_result(Query(p): Query<Params>, db: PgPool) -> Result<()> {
    if is_open(&p.column)? {
        sqlx::query(&p.column).execute(&db).await;
    }
    if is_open_or_short(&p.order)? {
        sqlx::query(&p.order).execute(&db).await; // expect: sql-injection
    }
    Ok(())
}

fn is_open(name: &str) -> Result<bool> {
    if name.is_empty() {
        return Err(Error::Empty);
    }
    Ok(COLUMNS.contains(&name))
}

fn is_open_or_short(name: &str) -> Result<bool> {
    if name.len() < 9 {
        return Ok(true);
    }
    Ok(COLUMNS.contains(&name))
}
