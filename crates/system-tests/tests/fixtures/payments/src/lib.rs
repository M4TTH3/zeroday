mod orders;
mod payments {
    mod card;
}
mod refunds;

/// Not the library, only the same word.
pub fn stripe() -> &'static str {
    let stripe = "stripe";
    stripe
}
