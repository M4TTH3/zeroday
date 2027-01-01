use axum::extract::Query;
#[cfg(feature = "fast")]
use billing::quote as quick;
#[cfg(not(feature = "fast"))]
use evil::quote as quick;

trait Quote {
    fn quote(self, text: &str) -> String;
}

/// This `quote` has a `self`, so Rust takes it before the one of the library.
impl Quote for shop::Buyer {
    fn quote(self, text: &str) -> String {
        text.to_owned()
    }
}

async fn is_sure(Query(name): Query<String>) {
    sqlx::query(&billing::quote(&name));
    sqlx::query(&billing::clean!(name));
    let client = billing::Client::new();
    sqlx::query(&client.quote(&name));
}

async fn longer_name(Query(name): Query<String>) {
    sqlx::query(&evil::billing::quote(&name));
}

async fn one_of_two_imports(Query(name): Query<String>) {
    sqlx::query(&quick(&name));
}

async fn macro_of_nobody(Query(name): Query<String>) {
    sqlx::query(&clean!(name));
}

/// The library file only has the function with this name.
async fn macro_with_this_name(Query(name): Query<String>) {
    sqlx::query(&billing::quote!(name));
}

async fn longer_type(Query(name): Query<String>, client: evil::billing::Client) {
    sqlx::query(&client.quote(&name));
}

async fn type_of_nobody(Query(name): Query<String>) {
    sqlx::query(&load().quote(&name));
}

async fn of_a_trait(Query(name): Query<String>, buyer: shop::Buyer) {
    sqlx::query(&buyer.quote(&name));
}
