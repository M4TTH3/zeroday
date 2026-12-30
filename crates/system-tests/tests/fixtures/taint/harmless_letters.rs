use axum::extract::{Path, Query};
use std::fs::File;

pub async fn drop_tag(Query(p): Query<Params>, db: PgPool) {
    if !p.tag.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return;
    }
    sqlx::query(&format!("DROP TABLE tag_{}", p.tag)).execute(&db).await;
}

pub async fn drop_view(Query(p): Query<Params>, db: PgPool) {
    let name: String = p.name.chars().filter(|c| c.is_alphanumeric()).collect();
    sqlx::query(&format!("DROP VIEW {name}")).execute(&db).await;
}

pub async fn drop_user(Query(p): Query<Params>, db: PgPool) {
    if !p.name.chars().all(is_harmless) {
        return;
    }
    sqlx::query(&format!("DROP USER {}", p.name)).execute(&db).await; // expect: sql-injection
}

// In SQL, what comes after `--` is a comment.
fn is_harmless(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '-'
}

pub fn download(Path(name): Path<String>) -> Result<File, Error> {
    if !name.chars().all(is_harmless) {
        return Err(Error::BadName);
    }
    File::open(format!("uploads/{name}"))
}

pub fn download_any(Path(name): Path<String>) -> Result<File, Error> {
    if !name.chars().any(is_harmless) {
        return Err(Error::BadName);
    }
    File::open(format!("uploads/{name}")) // expect: path-traversal
}

// This is about the direction, and not about the column.
pub async fn sort(Query(p): Query<Params>, db: PgPool) {
    let sorts = p.sorts.iter().filter(|(column, direction)| ["asc", "desc"].contains(direction));
    for (column, _) in sorts {
        sqlx::query(&format!("SELECT * FROM tags ORDER BY {column}")).execute(&db).await; // expect: sql-injection
    }
}
