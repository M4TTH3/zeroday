//! What the library `dashmap` does. A `DashMap<Id, User>` is a map that many can use at the same
//! time, so it lends out each value together with a lock.

use crate::ty::{TUPLE, Type, iterator, option};

/// What `users.get(&id)` gives. It stands for the value, as a `&` does. If the code writes this
/// type down, it also has the one of the key in front.
const ITEM: &str = "dashmap::mapref::one::Ref";

/// What a method gives. `None` if the `owner` is another type, or if nobody knows.
pub(crate) fn of_method(owner: &Type, method: &str) -> Option<Type> {
    if owner.name == ITEM {
        let is_value = matches!(method, "value" | "value_mut");
        return owner
            .args
            .last()
            .filter(|_| is_value)
            .cloned()
            .map(Type::lent);
    }
    let [key, value, ..] = &owner.args[..] else {
        return None;
    };
    if !owner.is_one_of(&["DashMap"]) {
        return None;
    }
    let item = || Type::new(ITEM, vec![value.clone()]);
    match method {
        "get" | "get_mut" => Some(option(item())),
        "iter" | "iter_mut" => Some(iterator(item())),
        "insert" => Some(option(value.clone())),
        "remove" | "remove_if" => Some(option(Type::new(TUPLE, vec![key.clone(), value.clone()]))),
        "entry" => Some(Type::new("Entry", owner.args.clone())),
        "contains_key" | "is_empty" => Some(Type::plain("bool")),
        "len" => Some(Type::plain("usize")),
        _ => None,
    }
}
