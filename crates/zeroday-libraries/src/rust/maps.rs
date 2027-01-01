//! Maps, lists and caches of `dashmap`, `im`, `indexmap`, `lru`, `moka`, `arrayvec` and `smallvec`.

use zeroday_ast::{CallFact, Facts, InMap, Library, Passes, TypeFact, in_map, is, passes};

pub fn library() -> Library {
    Library::rust("maps")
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
        .opened_by(&["Ref", "RefMut"], &["value", "value_mut"])
}
