use crate::log;

pub fn save(name: &str) {
    log::write(crate::web::pages::title(name)); // expect: no-module-loops
}
