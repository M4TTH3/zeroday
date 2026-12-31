//! What a change does to how many items a list has, or to how long a text is.

use zeroday_ast::takes_a_number;

use super::changes::Effect;
use crate::Code;

/// How long a list or text is after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Length {
    Same,
    /// Not longer than before.
    Smaller,
    /// Not shorter than before.
    Larger,
    Other,
}

impl Length {
    pub fn after(change: Code, effect: Effect) -> Self {
        match effect {
            // `text += "more"` and `write!(text, ..)`
            Effect::Larger => Length::Larger,
            Effect::Inside if change.sure_targets().is_empty() => {
                Length::after_method(change.name(), change.args().len())
            }
            _ => Length::Other,
        }
    }

    /// For a method of a library with this many inputs.
    fn after_method(name: &str, inputs: usize) -> Self {
        match name {
            // `list.swap(&mut other)` takes all of the other one. What `lock.get_mut()` gives is
            // the list.
            "swap" if inputs != 2 => Length::Other,
            "get_mut" if inputs != 1 => Length::Other,
            "as_mut_slice"
            | "chunks_exact_mut"
            | "chunks_mut"
            | "clone_from_slice"
            | "copy_from_slice"
            | "copy_within"
            | "fill"
            | "first_mut"
            | "get_mut"
            | "iter_mut"
            | "last_mut"
            | "make_ascii_lowercase"
            | "make_ascii_uppercase"
            | "reserve"
            | "reverse"
            | "rotate_left"
            | "rotate_right"
            | "shrink_to_fit"
            | "split_at_mut"
            | "swap"
            | "values_mut" => Length::Same,
            _ if name.starts_with("sort") => Length::Same,
            // `copy_to_bytes` and the like are from `bytes::Buf`.
            "advance" | "clear" | "copy_to_bytes" | "copy_to_slice" | "dedup" | "dedup_by"
            | "dedup_by_key" | "drain" | "pop" | "pop_back" | "pop_front" | "remove" | "retain"
            | "retain_mut" | "split_off" | "split_to" | "swap_remove" | "truncate" => {
                Length::Smaller
            }
            _ if takes_a_number(name) => Length::Smaller,
            "append" | "extend" | "extend_from_slice" | "insert" | "insert_str" | "push"
            | "push_back" | "push_front" | "push_str" => Length::Larger,
            _ => Length::Other,
        }
    }
}
