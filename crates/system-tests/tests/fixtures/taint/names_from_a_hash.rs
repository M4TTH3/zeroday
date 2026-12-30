use axum::extract::Query;
use sha2::{Digest, Sha256};
use std::fs::File;

pub fn cached(Query(p): Query<Params>) -> Result<File, Error> {
    let mut hash = Sha256::new();
    hash.update(p.url.as_bytes());
    let name = hex::encode(hash.finalize());
    File::open(format!("cache/{name}"))
}

pub fn cached_by_name(Query(p): Query<Params>) -> Result<File, Error> {
    let mut name = String::new();
    name.push_str(&p.url);
    let name = hex::decode(name)?;
    File::open(format!("cache/{name:?}")) // expect: path-traversal
}

pub fn cached_with_ending(Query(p): Query<Params>) -> Result<File, Error> {
    let mut name = blake3::hash(p.url.as_bytes()).to_hex();
    name.push_str(&p.ending);
    File::open(format!("cache/{name}")) // expect: path-traversal
}
