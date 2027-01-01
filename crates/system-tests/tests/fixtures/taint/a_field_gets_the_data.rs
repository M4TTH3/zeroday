pub struct User {
    pub id: u64,
    pub bio: String,
}

pub struct Page {
    pub title: String,
    pub html: String,
}

macro_rules! fill {
    ($page:expr, $text:expr) => {
        $page.html = $text;
    };
}

macro_rules! page {
    ($text:expr) => {
        Page { title: String::new(), html: $text }
    };
}

pub fn with_a_macro(user: User, page: &mut Page) {
    fill!(page, user.bio); // expect: own-data-less
}

pub fn a_new_one_with_a_macro(user: User) -> Page {
    page!(user.bio) // expect: own-data-less
}

pub fn of_an_item(users: &[User], page: &mut Page) {
    for user in users {
        page.html = user.bio.clone(); // expect: own-data-less
    }
}

pub fn in_a_pattern(user: Option<User>, page: &mut Page) {
    let Some(User { bio, .. }) = user else { return };
    page.html = bio; // expect: own-data-less
}

pub fn in_a_result(user: Result<Option<User>>, page: &mut Page) {
    if let Ok(Some(User { bio, id })) = user {
        page.title = id.to_string();
        page.html = bio; // expect: own-data-less
    }
}

pub fn after_an_error(page: &mut Page) -> Result<()> {
    let bio = load()?.bio;
    page.html = bio; // expect: own-data-less
    Ok(())
}

fn load() -> Result<User> {
    other::load()
}
