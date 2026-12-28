use axum::extract::Query;

// This check is one that zeroday does not understand.
pub async fn list(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if !["id", "score"].iter().any(|name| *name == p.sort) {
        return Err(Error::BadSort);
    }
    let q = format!("SELECT * FROM posts ORDER BY {}", p.sort);
    sqlx::query(&q).execute(&db).await; // expect: sql-list dismissed
    Ok(())
}

// And this is one that it does.
pub async fn users(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if !["id", "name"].contains(&p.sort.as_str()) {
        return Err(Error::BadSort);
    }
    let sort = match p.order.as_str() {
        "asc" | "desc" => format!("{} {}", p.sort, p.order),
        _ => p.sort,
    };
    sqlx::query(&format!("SELECT * FROM users ORDER BY {sort}")).execute(&db).await;
    Ok(())
}

pub async fn posts(Query(p): Query<Params>, db: PgPool) {
    tokio::select! {
        name = read(&p.name) => {
            sqlx::query(&format!("SELECT * FROM posts WHERE name = '{name}'")).execute(&db).await; // expect: sql-list dismissed
        }
        _ = shutdown() => {}
    }
}
