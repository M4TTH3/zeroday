use std::cell::UnsafeCell;
use std::sync::atomic::AtomicBool;

pub struct Slot<T> {
    is_taken: AtomicBool,
    value: UnsafeCell<Option<T>>,
}

unsafe impl<T: Send> Send for Slot<T> {}
unsafe impl<T> Sync for Slot<T> {} // expect: send-without-bound

impl<T> Slot<T> {
    pub fn new(value: T) -> Self {
        Slot {
            is_taken: AtomicBool::new(false),
            value: UnsafeCell::new(Some(value)),
        }
    }

    pub fn take(&self) -> Option<T> {
        match self.is_taken.swap(true, Ordering::AcqRel) {
            false => unsafe { (*self.value.get()).take() },
            true => None,
        }
    }
}

/// It has a number, and no `T`.
pub struct Id<T> {
    number: u32,
    of: PhantomData<*const T>,
}

unsafe impl<T> Send for Id<T> {}
unsafe impl<T> Sync for Id<T> {}

impl<T> Id<T> {
    pub fn new(number: u32) -> Self {
        Id { number, of: PhantomData }
    }
}

/// Each thread can get the same `&T`, so `Send` is not enough.
pub struct Lazy<T> {
    value: UnsafeCell<Option<T>>,
    start: fn() -> T,
}

unsafe impl<T: Send> Sync for Lazy<T> {} // expect: send-without-bound

impl<T> Lazy<T> {
    pub const fn new(start: fn() -> T) -> Self {
        Lazy { value: UnsafeCell::new(None), start }
    }

    pub fn get(&self) -> Option<&T> {
        unsafe { (*self.value.get()).as_ref() }
    }
}
