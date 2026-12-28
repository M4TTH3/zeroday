use axum::extract::Query;
use tokio::sync::mpsc::{Receiver, channel};

async fn work(
    mut jobs: Receiver<String>, // route: sql-injection
    db: Db,
) {
    while let Some(q) = jobs.recv().await { // route: sql-injection
        sqlx::query(&q).execute(&db).await; // expect: sql-injection
    }
}

pub async fn start(
    Query(p): Query<Params>, // route: sql-injection
    db: Db,
) {
    let (sender, jobs) = channel(8);
    tokio::spawn(work(jobs, db)); // route: sql-injection
    sender.send(p.command).await; // route: sql-injection
}
