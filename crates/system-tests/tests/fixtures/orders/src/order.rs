pub struct Order {
    pub price: u64,
}

impl Order {
    pub fn new(price: u64) -> Self {
        Order { price }
    }
}
