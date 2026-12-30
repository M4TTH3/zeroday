use axum::extract::Query;
use base64::prelude::*;
use std::fs::File;

// A name with only letters, digits, `-` and `_` stays in the folder.
pub fn cached(Query(p): Query<Params>) -> Result<File, Error> {
    let name = BASE64_URL_SAFE_NO_PAD.encode(&p.url);
    Ok(File::open(format!("cache/{name}"))?)
}

pub fn cached_as_hex(Query(p): Query<Params>) -> Result<File, Error> {
    Ok(File::open(format!("cache/{}", hex::encode(&p.url)))?)
}

// Anything can come out of these.
pub fn decoded(Query(p): Query<Params>) -> Result<File, Error> {
    let name = String::from_utf8(BASE64_URL_SAFE_NO_PAD.decode(&p.name)?)?;
    Ok(File::open(format!("cache/{name}"))?) // expect: path-traversal
}

pub fn cached_as_text(Query(p): Query<Params>) -> Result<File, Error> {
    Ok(File::open(format!("cache/{}", text::encode(&p.url)))?) // expect: path-traversal
}

mod text {
    pub fn encode(name: &str) -> String {
        name.replace(' ', "+")
    }
}
