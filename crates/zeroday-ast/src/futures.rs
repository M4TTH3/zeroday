//! What `tokio`, `futures` and the like do with a future, and what a list gives of its items.
//!
//! Some questions follow what a call gives, up to where somebody looks at it. They only ask this
//! table, so that none of them has to know a library. A language with other names for the same things
//! needs a table like this, and no other walk.

use crate::{Gives, gives};

/// What some code does with a future that it gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waits {
    /// Gives a future that gives the same, or at least the same error, as in `Box::pin(future)`.
    Same,
    /// Gives a future that can stop this one before its end, as in `timeout(limit, future)`. What it
    /// gives is in one more `Result`, which says if there was enough time.
    Limited,
    /// Starts it, and does not wait, as in `spawn(future)`. Whoever waits for the task gets what it
    /// gives in one more `Result`, which says if the task got to its end.
    InTask,
    /// Runs it to its end and gives what it gives, as in `block_on(future)`.
    Here,
    /// Runs all of them and gives what each of them gives, as in `join!(one, other)`.
    Each,
    /// Runs all of them until one has an error, as in `try_join!(one, other)`. That is then the error
    /// of all.
    AllGood,
}

/// What a function, a method or a macro does with a future, by its name. `None` if it can be
/// anything.
pub fn waits(name: &str) -> Option<Waits> {
    Some(match name {
        "err_into" | "inspect_err" | "inspect_ok" | "map_err" | "new" | "pin" | "pin_mut" => {
            Waits::Same
        }
        "timeout" | "timeout_at" => Waits::Limited,
        "block_on" => Waits::Here,
        "join" | "join3" | "join4" | "join5" | "join_all" => Waits::Each,
        "try_join" | "try_join3" | "try_join4" | "try_join5" | "try_join_all" => Waits::AllGood,
        _ if name.contains("spawn") => Waits::InTask,
        _ if gives(name) == Some(Gives::Around) => Waits::Same,
        _ => return None,
    })
}

/// Whether a type with this name is a task, as in [`Waits::InTask`].
pub fn is_task(ty: &str) -> bool {
    matches!(ty, "JoinHandle" | "ScopedJoinHandle")
}

/// What a method of a list, an iterator or a set of tasks gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listed {
    /// All items, as `iter` and `collect` do.
    All,
    /// One item in a `Some`, and a `None` after the last one, as in `tasks.join_next()`.
    Next,
    /// What a closure makes of each of them, as in `map`.
    Mapped,
    /// Something about all of them, if a closure looks at each. That is so for `all` and `for_each`.
    /// It can stop after the first one that it does not like.
    Asked,
    /// Each in a pair with something else. This says whether it comes first, as in `zip`.
    Paired {
        /// Whether it is the first one of the two.
        first: bool,
    },
    /// Nothing that says what the items are, as in `len`.
    Size,
}

/// What a method gives of the items that it is called on, by its name. `None` if it can be anything,
/// as for `filter`.
pub fn listed(method: &str) -> Option<Listed> {
    Some(match method {
        "by_ref" | "chain" | "collect" | "drain" | "into_iter" | "iter" | "iter_mut" | "rev"
        | "try_collect" => Listed::All,
        "join_next" | "next" | "pop" | "pop_back" | "pop_front" => Listed::Next,
        "map" => Listed::Mapped,
        "all" | "any" | "for_each" | "try_for_each" => Listed::Asked,
        "zip" => Listed::Paired { first: true },
        "enumerate" => Listed::Paired { first: false },
        "capacity" | "clear" | "count" | "is_empty" | "len" | "reserve" => Listed::Size,
        _ if gives(method) == Some(Gives::Same) => Listed::All,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_happens_to_a_future() {
        for (name, expected) in [
            ("pin", Some(Waits::Same)),
            ("boxed", Some(Waits::Same)),
            ("map_err", Some(Waits::Same)),
            ("timeout", Some(Waits::Limited)),
            ("spawn_local", Some(Waits::InTask)),
            ("block_on", Some(Waits::Here)),
            ("join_all", Some(Waits::Each)),
            ("try_join", Some(Waits::AllGood)),
            // These can give something else, or nobody knows them.
            ("then", None),
            ("map", None),
            ("select_ok", None),
            ("with_retry", None),
        ] {
            assert_eq!(waits(name), expected, "{name}");
        }
    }

    #[test]
    fn knows_the_type_of_a_task() {
        assert!(is_task("JoinHandle") && is_task("ScopedJoinHandle"));
        // One of these has no answer, or one after the other.
        assert!(!is_task("AbortHandle") && !is_task("JoinSet"));
    }

    #[test]
    fn says_what_a_list_gives() {
        for (method, expected) in [
            ("into_iter", Some(Listed::All)),
            ("clone", Some(Listed::All)),
            ("join_next", Some(Listed::Next)),
            ("map", Some(Listed::Mapped)),
            ("any", Some(Listed::Asked)),
            ("enumerate", Some(Listed::Paired { first: false })),
            ("len", Some(Listed::Size)),
            // These leave some of them out.
            ("filter", None),
            ("flatten", None),
            ("first", None),
        ] {
            assert_eq!(listed(method), expected, "{method}");
        }
    }
}
