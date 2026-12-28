//! Keeps going when something panics.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

thread_local! {
    static CATCHING: Cell<bool> = const { Cell::new(false) };
    static MESSAGE: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Runs something that may panic. Gives the message instead of printing it.
pub fn catch<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !CATCHING.get() {
                return usual(info);
            }
            let message = info.payload_as_str().unwrap_or("no message");
            let place = info
                .location()
                .map(|at| format!(" at {}:{}", at.file(), at.line()));
            MESSAGE.set(format!("{message}{}", place.unwrap_or_default()));
        }));
    });
    let before = CATCHING.replace(true);
    let result = catch_unwind(AssertUnwindSafe(work));
    CATCHING.set(before);
    result.map_err(|_| MESSAGE.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_gives_its_message() {
        let error = catch(|| panic!("oh no {}", 1)).unwrap_err();
        assert!(error.starts_with("oh no 1 at "), "{error}");
        assert_eq!(catch(|| ()), Ok(()));
    }
}
