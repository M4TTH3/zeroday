use crate::db::{self, Row};
use crate::text::{is_word, starts_with};
use crate::web::Signed;

pub fn search(Signed(name): Signed<String>) -> Vec<Row> { // route: own-names
    let filter = starts_with("name", &name); // route: own-names
    db::raw(&filter) // expect: own-names
}

pub fn search_words(Signed(name): Signed<String>) -> Vec<Row> {
    if !is_word(&name) {
        return Vec::new();
    }
    db::raw(&starts_with("name", &name))
}
