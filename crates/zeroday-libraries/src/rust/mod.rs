//! The libraries of Rust.

use zeroday_ast::Library;

mod arc_swap;
mod browsers;
mod builders;
mod channels;
mod clickhouse;
mod clients;
mod cloud_databases;
mod diesel;
mod encodings;
mod errors;
mod expect;
mod file_formats;
mod file_servers;
mod files;
mod ftp;
mod futures;
mod git2;
mod hashes;
mod http;
mod http_clients;
mod hyper;
mod images;
mod itertools;
mod key_value_stores;
mod kube;
mod maps;
mod messages;
mod mysql;
mod numbers;
mod other_databases;
mod parsers;
mod pingora;
mod polars;
mod pools;
mod postgres;
mod processes;
mod random;
mod reqwest;
mod rusqlite;
mod scylla;
mod sea_orm;
mod sea_query;
mod search;
mod serde_json;
mod small_macros;
mod sql;
mod sqlx;
mod ssh;
mod std;
mod tempfile;
mod terminals;
mod tide;
mod tokio;
mod tracing;
mod tungstenite;
mod unix;
mod values;
mod walkdir;
mod web;
mod zeroize;

/// Every library file for Rust.
pub fn all() -> Vec<Library> {
    vec![
        arc_swap::library(),
        browsers::library(),
        builders::library(),
        channels::library(),
        clickhouse::library(),
        clients::library(),
        cloud_databases::library(),
        diesel::library(),
        encodings::library(),
        errors::library(),
        expect::library(),
        file_formats::library(),
        file_servers::library(),
        files::library(),
        ftp::library(),
        futures::library(),
        git2::library(),
        hashes::library(),
        http::library(),
        http_clients::library(),
        hyper::library(),
        images::library(),
        itertools::library(),
        key_value_stores::library(),
        kube::library(),
        maps::library(),
        messages::library(),
        mysql::library(),
        numbers::library(),
        other_databases::library(),
        parsers::library(),
        pingora::library(),
        polars::library(),
        pools::library(),
        postgres::library(),
        processes::library(),
        random::library(),
        reqwest::library(),
        rusqlite::library(),
        scylla::library(),
        sea_orm::library(),
        sea_query::library(),
        search::library(),
        serde_json::library(),
        small_macros::library(),
        sql::library(),
        sqlx::library(),
        ssh::library(),
        std::library(),
        tempfile::library(),
        terminals::library(),
        tide::library(),
        tokio::library(),
        tracing::library(),
        tungstenite::library(),
        unix::library(),
        values::library(),
        walkdir::library(),
        web::library(),
        zeroize::library(),
    ]
}
