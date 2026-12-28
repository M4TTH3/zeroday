use crate::auth;

pub fn show() {
    auth::check_permission();
}

pub fn edit() {
    auth::admin_only();
}

pub fn delete() { // expect: check-permission
    println!("deleted");
}
