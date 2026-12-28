pub mod pages;
pub mod text;

pub struct User {
    pub id: u64,
    pub bio: String,
}

pub struct Page {
    pub title: String,
    pub html: String,
}
