//! What still goes wrong after one rewrite, and why. The test says when one of them starts to
//! work, and then it has to go from this list.

use crate::seeds::SEEDS;

struct Known {
    why: &'static str,
    /// The seeds that go wrong.
    seeds: &'static [&'static str],
    rewrites: &'static [&'static str],
}

/// Nobody knows any more which field the data was in, so all of them count.
const FIELDS: &[&str] = &[
    "another field",
    "another field of a field",
    "a field next to it",
    "another element of a tuple",
    "another case of an enum",
];

/// The type is lost too, so nobody knows that a field is a number.
const FIELDS_AND_TYPES: &[&str] = &[
    "another field",
    "another field of a field",
    "a field next to it",
    "another element of a tuple",
    "another case of an enum",
    "a number in all inputs",
];

const ALL: &[Known] = &[
    Known {
        why: "a map counts as a whole, because its items are pairs and `get` gives one half",
        seeds: FIELDS_AND_TYPES,
        rewrites: &[
            "map",
            "map entry",
            "map entry that is set",
            "map get",
            "map get_mut",
            "map index",
            "map keys",
            "map values",
        ],
    },
    Known {
        why: "the same, but we still know the type of an item",
        seeds: FIELDS,
        rewrites: &["map entry with a list", "map in a loop", "map with collect"],
    },
    Known {
        why: "a map has an `insert` with two inputs too, and nobody knows the type of the list",
        seeds: FIELDS_AND_TYPES,
        rewrites: &["list with insert"],
    },
    Known {
        why: "nobody reads what your own macro does with its inputs",
        seeds: FIELDS_AND_TYPES,
        rewrites: &[
            "macro",
            "macro that calls a function",
            "macro that makes a function",
            "macro with ?",
            "macro with a block",
            "macro with a list",
        ],
    },
    Known {
        why: "MISSED: nobody sees that your own macro makes a variable",
        seeds: &[
            "text",
            "text in a text",
            "a field",
            "a field of a field",
            "an element of a tuple",
            "a case of an enum",
            "a named field of a case",
            "all inputs",
            "an option",
            "a list",
            "a value that is only sometimes replaced",
            "another field is replaced",
            "a check that does not help",
        ],
        rewrites: &["macro with a let"],
    },
    Known {
        why: "what the closure gives goes into it again, so its fields can be anywhere",
        seeds: FIELDS_AND_TYPES,
        rewrites: &["iterator fold"],
    },
    Known {
        why: "the same, but we still know the type",
        seeds: FIELDS,
        rewrites: &["iterator reduce"],
    },
    Known {
        why: "the method puts it into a new tuple or a case",
        seeds: FIELDS_AND_TYPES,
        rewrites: &[
            "iterator partition",
            "list with split_first",
            "option map with a case",
        ],
    },
    Known {
        why: "what comes out of a closure that is an input or a field is a guess",
        seeds: FIELDS,
        rewrites: &[
            "closure behind dyn",
            "closure that is passed on",
            "closure with data that is passed on",
            "function that is passed on",
        ],
    },
    Known {
        why: "the same, and the type of the closure is not written",
        seeds: FIELDS_AND_TYPES,
        rewrites: &[
            "closure in a field",
            "function that makes a closure",
            "function that makes a closure with an input",
        ],
    },
    Known {
        why: "`into` can go to any `From`, so what comes out is a guess",
        seeds: FIELDS,
        rewrites: &[
            "Into",
            "TryInto",
            "impl Into",
            "generic function with where",
        ],
    },
    Known {
        why: "Rust calls the method of a trait here, and the code does not name it",
        seeds: FIELDS,
        rewrites: &[
            "Deref by itself",
            "own FromIterator",
            "own iterator in a loop",
        ],
    },
    Known {
        why: "the same, and the type after `*` is not known",
        seeds: FIELDS_AND_TYPES,
        rewrites: &["Deref"],
    },
    Known {
        why: "a value is written through a method, which does not say where it goes",
        seeds: FIELDS,
        rewrites: &["method that gives a reference to change"],
    },
    Known {
        why: "nobody follows more than three fields in each other",
        seeds: &["another field of a field"],
        rewrites: &[
            "field of a field",
            "generic struct with a trait",
            "nested tuple",
            "struct with a dyn trait",
        ],
    },
    Known {
        why: "a tuple has no name, so a method of it is only a guess",
        seeds: &["another element of a tuple"],
        rewrites: &[
            "From back again",
            "trait method for all types",
            "trait method for another type",
        ],
    },
];

/// Each rewrite with a seed that it breaks.
pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    let pairs = |known: &'static Known| {
        let rewrites = known.rewrites.iter();
        rewrites.flat_map(|&rewrite| known.seeds.iter().map(move |&seed| (rewrite, seed)))
    };
    ALL.iter().flat_map(pairs)
}

/// Whether a rewrite is in the list for a seed with the same answer. With a second rewrite,
/// what is lost can matter to more of them.
pub fn can_be_wrong(rewrite: &str, is_bug: bool) -> bool {
    let has_answer = |name: &&str| {
        SEEDS
            .iter()
            .any(|seed| seed.name == *name && seed.is_bug == is_bug)
    };
    let mut fitting = ALL
        .iter()
        .filter(|known| known.seeds.iter().any(has_answer));
    fitting.any(|known| known.rewrites.contains(&rewrite))
}

/// The reason is only for people, but there has to be one.
#[test]
fn each_has_a_reason() {
    assert!(ALL.iter().all(|known| !known.why.is_empty()));
}
