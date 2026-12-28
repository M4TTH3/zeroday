use stripe::Charge; // expect: stripe-in-payments

/// What came in through the import is only reported there.
pub fn order() -> Charge {
    Charge::create(100)
}
