//! The libraries of Rust.

use zeroday_ast::Library;

mod browsers;
mod clickhouse;
mod cloud_databases;
mod diesel;
mod expect;
mod file_formats;
mod file_servers;
mod files;
mod ftp;
mod git2;
mod http_clients;
mod hyper;
mod images;
mod key_value_stores;
mod kube;
mod messages;
mod mysql;
mod other_databases;
mod pingora;
mod polars;
mod pools;
mod postgres;
mod processes;
mod reqwest;
mod rusqlite;
mod scylla;
mod sea_orm;
mod search;
mod sqlx;
mod ssh;
mod std;
mod tempfile;
mod terminals;
mod tide;
mod tungstenite;
mod unix;
mod walkdir;

/// Every library file for Rust.
pub fn all() -> Vec<Library> {
    vec![
        browsers::library(),
        clickhouse::library(),
        cloud_databases::library(),
        diesel::library(),
        expect::library(),
        file_formats::library(),
        file_servers::library(),
        files::library(),
        ftp::library(),
        git2::library(),
        http_clients::library(),
        hyper::library(),
        images::library(),
        key_value_stores::library(),
        kube::library(),
        messages::library(),
        mysql::library(),
        other_databases::library(),
        pingora::library(),
        polars::library(),
        pools::library(),
        postgres::library(),
        processes::library(),
        reqwest::library(),
        rusqlite::library(),
        scylla::library(),
        sea_orm::library(),
        search::library(),
        sqlx::library(),
        ssh::library(),
        std::library(),
        tempfile::library(),
        terminals::library(),
        tide::library(),
        tungstenite::library(),
        unix::library(),
        walkdir::library(),
    ]
}
