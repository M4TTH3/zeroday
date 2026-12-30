//! The icon next to the clock.

pub fn show() -> i32 {
    std::os::unix::process::parent_id() as i32 // expect: builds-on-windows
}
