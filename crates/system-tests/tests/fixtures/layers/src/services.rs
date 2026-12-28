use crate::db;

pub fn user_name(id: u64) -> String {
    db::find_user(id);
    String::new()
}
