use crate::text::{bold, escape};
use crate::{Page, User};

#[get("/hello")]
pub fn hello(name: String) -> Page { // route: own-data
    Page {
        title: name.clone(),
        html: bold(&name), // expect: own-data
    }
}

#[get("/safe")]
pub fn safe_hello(name: String) -> Page {
    Page {
        title: name.clone(),
        html: escape(&name),
    }
}

pub fn profile(user: &User, page: &mut Page) {
    page.title = user.id.to_string();
    let bio = user.bio.trim(); // route: own-data
    page.html = bio.to_owned(); // expect: own-data
}

/// No visitor can call this one.
pub fn footer(text: String) -> Page {
    Page {
        title: String::new(),
        html: text,
    }
}
