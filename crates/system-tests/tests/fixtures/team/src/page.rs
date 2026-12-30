use crate::store::Order;

pub fn show_order(order: Order) -> String {
    format!("{} for {}", order.id, order.owner)
}
