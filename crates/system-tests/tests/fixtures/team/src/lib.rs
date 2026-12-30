//! A small shop that breaks each rule of the team once.

mod audit;
mod auth;
mod page;
mod shop;
mod store;

pub use shop::run;

/// Which language the shop has.
#[deprecated(note = "there is only one now")]
pub fn language() -> &'static str { // expect: explain-the-api
    "en"
}

/// Reads the prices again.
///
/// # Errors
///
/// If there is no file with prices.
pub fn reload() -> std::io::Result<String> {
    std::fs::read_to_string("prices")
}
