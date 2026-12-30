use axum::extract::{Path, State};
use pg_escape::{quote_identifier, quote_literal};
use postgres_protocol::escape::escape_literal;
use sql_builder::prelude::*;

pub async fn drop_table(
    Path(name): Path<String>, // route: sql-injection
    State(pool): State<PgPool>,
) -> Result<(), Error> {
    let command = format!("DROP TABLE {}", name.trim()); // route: sql-injection
    sqlx::query(&command).execute(&pool).await?; // expect: sql-injection
    Ok(())
}

pub async fn drop_view(Path(name): Path<String>, State(pool): State<PgPool>) -> Result<(), Error> {
    let command = format!("DROP VIEW {}", quote_identifier(&name));
    sqlx::query(&command).execute(&pool).await?;
    Ok(())
}

pub async fn notify(Path(text): Path<String>, State(pool): State<PgPool>) -> Result<(), Error> {
    let command = format!("NOTIFY news, {}", quote_literal(&text));
    sqlx::query(&command).execute(&pool).await?;
    let command = format!("NOTIFY old_news, {}", escape_literal(&text));
    sqlx::query(&command).execute(&pool).await?;
    let command = format!("NOTIFY all_news, {}", quote(&text));
    sqlx::query(&command).execute(&pool).await?;
    Ok(())
}
