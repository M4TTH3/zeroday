use super::super::db as storage; // expect: layers
use crate::services;

pub fn show(id: u64) -> String {
    services::user_name(id)
}

pub fn delete(id: u64) {
    storage::find_user(id);
    shop::db::find_user(id); // expect: layers
}
