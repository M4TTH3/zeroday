use std::os::unix::fs::PermissionsExt; // expect: runs-on-windows

pub struct Order {
    pub id: u64,
    pub owner: u64,
}

pub fn delete(id: u64) -> Result<(), String> {
    println!("{id}");
    Ok(())
}

pub fn find_order(id: u64) -> Order {
    Order { id, owner: 1 }
}

pub fn list_orders(count: usize) -> Vec<Order> {
    (0..count as u64).map(find_order).collect()
}

pub fn is_private(file: &std::fs::Metadata) -> bool {
    file.permissions().mode() & 0o077 == 0
}
