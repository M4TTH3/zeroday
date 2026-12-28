mod order;

use order::Order;

pub fn good() -> Order {
    Order::new(5)
}

pub fn bad() -> Order {
    Order { price: 5 } // expect: approved-orders
}

/// This only reads an order.
pub fn price(order: Order) -> u64 {
    let Order { price } = order;
    price
}
