pub mod pages;

use crate::db;

pub fn handle(name: &str) {
    db::save(name);
}
