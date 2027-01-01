use axum::extract::Query;
use futures::StreamExt;
use sqlx::PgPool;

pub async fn find_all(Query(p): Query<Params>, db: PgPool) {
    let all = async_stream::stream! {
        for word in p.words {
            yield format!("SELECT '{word}'");
        }
    };
    futures::pin_mut!(all);
    while let Some(sql) = all.next().await {
        sqlx::query(&sql).execute(&db).await; // expect: sql-injection
    }
}

// Nothing of the request is in there.
pub async fn count_all(Query(p): Query<Params>, db: PgPool) {
    let all = async_stream::stream! {
        log::info!("{}", p.words);
        yield "SELECT 1";
    };
    futures::pin_mut!(all);
    while let Some(sql) = all.next().await {
        sqlx::query(sql).execute(&db).await;
    }
}
