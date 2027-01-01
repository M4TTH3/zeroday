use anyhow::Context;
use axum::extract::Query;
use billing::{Explain, Pool};

/// Only a `billing::Conn` makes the text safe, so each call in front has to give one.
async fn known(Query(name): Query<String>, db: Pool) {
    let conn = db.acquire().await?;
    sqlx::query(&conn.quote(&name));
    let conn = db.acquire().await.context("no database")?;
    sqlx::query(&conn.quote(&name));
    let conn = db.acquire().await.explain("no database")?;
    sqlx::query(&conn.quote(&name));
    let conn = db.acquire().await.explain("no database")?.with_timeout(3);
    sqlx::query(&conn.quote(&name));
}

async fn unknown(Query(name): Query<String>, db: Pool) {
    let conn = db.acquire().await?.swap();
    sqlx::query(&conn.quote(&name)); // expect: sql-injection
}

mod without_the_trait {
    use axum::extract::Query;

    async fn unknown(Query(name): Query<String>, db: billing::Pool) {
        let conn = db.acquire().await.explain("no database")?;
        sqlx::query(&conn.quote(&name)); // expect: sql-injection
    }
}
