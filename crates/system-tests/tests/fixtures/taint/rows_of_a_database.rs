use axum::extract::Path;
use rusqlite::{Connection, Row, params};
use std::fs::File;

const FILE: &str = "SELECT path FROM files WHERE id = ?1";

// The path comes out of the table, and not out of the request.
pub fn download(Path(id): Path<String>, db: Connection) -> Result<File, Error> {
    let path: String = db.query_row(FILE, [&id], |row| row.get(0))?;
    Ok(File::open(path)?)
}

pub fn download_all(Path(user): Path<String>, db: Connection) -> Result<(), Error> {
    let mut files = db.prepare("SELECT path FROM files WHERE user = ?1")?;
    for path in files.query_map([&user], path_of)? {
        send(File::open(path?)?);
    }
    Ok(())
}

fn path_of(row: &Row) -> rusqlite::Result<String> {
    row.get(0)
}

// Nobody wrote down what `files` is, but only a database gets `params!`.
pub fn download_first(Path(user): Path<String>, files: Files) -> Result<File, Error> {
    let mut rows = files.find(params![user])?;
    Ok(File::open(rows.next()?.path)?)
}

pub async fn from_postgres(
    Path(id): Path<String>,
    db: tokio_postgres::Client,
) -> Result<File, Error> {
    let row = db.query_one("SELECT path FROM files WHERE id = $1", &[&id]).await?;
    let path: String = row.get(0);
    Ok(File::open(path)?)
}

// Here the ID is a part of the path too.
pub fn download_by_id(Path(id): Path<String>, db: Connection) -> Result<File, Error> {
    let path = db.query_row(FILE, [&id], |row| {
        let folder: String = row.get(0)?;
        Ok(format!("{folder}/{id}"))
    })?;
    Ok(File::open(path)?) // expect: path-traversal
}

pub fn download_from(Path(table): Path<String>, db: Connection) -> Result<File, Error> {
    let command = format!("SELECT path FROM {table}");
    let path: String = db.query_row(&command, [], |row| row.get(0))?; // expect: sql-injection
    Ok(File::open(path)?)
}

// Your own `query_row` can give back what it gets.
pub fn from_a_cache(Path(id): Path<String>, cache: Cache) -> Result<File, Error> {
    Ok(File::open(cache.query_row(&id, |id| id.to_owned()))?) // expect: path-traversal
}

pub struct Cache {
    folder: String,
}

impl Cache {
    fn query_row(&self, id: &str, name: impl Fn(&str) -> String) -> String {
        format!("{}/{}", self.folder, name(id))
    }
}

// Any cache gives back what is in there, and not the name of it.
pub fn from_moka(
    Path(id): Path<String>,
    files: moka::sync::Cache<String, String>,
) -> Result<File, Error> {
    Ok(File::open(files.get(&id)?)?)
}
