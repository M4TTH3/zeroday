//! Maps, lists and caches of `dashmap`, `im`, `indexmap`, `lru`, `moka`, `arrayvec` and `smallvec`.

use zeroday_ast::{CallFact, Facts, InMap, Library, Passes, TypeFact, in_map, is, passes, returns};

pub fn library() -> Library {
    let library = Library::rust("maps")
        .named(
            &["get_full", "shift_remove"],
            passes(Passes::First).and(is(&[CallFact::LooksUp])),
        )
        .named(&["try_entry"], is(&[CallFact::Part]))
        .named(&["key", "pair", "pair_mut"], is(&[CallFact::KeyToo]))
        .named(
            &["alter", "alter_all", "try_insert"],
            is(&[CallFact::FillsShared]),
        )
        .named_with(1, &["peek_mut"], is(&[CallFact::WholeItem]))
        .named_with(1, &["key"], in_map(InMap::KeyOfItem))
        .named_with(1, &["value", "value_mut"], in_map(InMap::ValueOfItem))
        .named_with(2, &["peek_mut", "shift_remove"], in_map(InMap::Values))
        .named_with(3, &["get_with", "try_get_with"], in_map(InMap::Fills))
        .named_with(3, &["put"], in_map(InMap::Puts))
        .method("dashmap::DashMap::remove", in_map(InMap::Pair))
        .types(&["dashmap::DashMap"], TypeFact::KeepsKeys)
        .types(
            &["*DashMap", "*IndexMap", "*LruCache", "*OrdMap"],
            TypeFact::Map,
        )
        // A `Cache<User>` can also be for only one user.
        .types(&["Cache"], TypeFact::MapOfTwo)
        .types(&["*DashSet", "*IndexSet", "*OrdSet"], TypeFact::List)
        .types(&["Cache", "DashMap", "DashSet"], TypeFact::Shares)
        .types(
            &["ArrayVec", "DashMap", "IndexMap", "SmallVec"],
            TypeFact::LikeStd,
        )
        .types(&["IndexMap", "IndexSet"], TypeFact::OnlyItsOwn)
        // What a `DashMap` lends out.
        .opened_by(&["Ref", "RefMut"], &["value", "value_mut"]);
    with_types(library)
}

/// Many can use a `DashMap<Id, User>` at the same time, so it lends out each value together with a
/// lock. That `Ref` stands for the value, as a `&` does.
fn with_types(library: Library) -> Library {
    library
        .methods(
            &["..::DashMap"],
            &["get", "get_mut"],
            returns("Self<_, V> -> Option<dashmap::mapref::one::Ref<V>>"),
        )
        .methods(
            &["..::DashMap"],
            &["iter", "iter_mut"],
            returns("Self<_, V> -> Iterator<dashmap::mapref::one::Ref<V>>"),
        )
        .methods(
            &["..::DashMap"],
            &["insert"],
            returns("Self<_, V> -> Option<V>"),
        )
        .methods(
            &["..::DashMap"],
            &["remove", "remove_if"],
            returns("Self<K, V> -> Option<(K, V)>"),
        )
        .methods(
            &["..::DashMap"],
            &["entry"],
            returns("Self<_, _> -> Entry<..>"),
        )
        .methods(
            &["..::DashMap"],
            &["contains_key", "is_empty"],
            returns("Self<_, _> -> bool"),
        )
        .methods(&["..::DashMap"], &["len"], returns("Self<_, _> -> usize"))
        // If the code writes this type down, it also has the one of the key in front.
        .methods(
            &["dashmap::mapref::one::Ref"],
            &["value", "value_mut"],
            returns("Self<.., V> -> &V"),
        )
}
