//! What the macros of the project do with what they get.
//!
//! In `macro_rules! add { ($x:ident, $y:expr) => { $x.push($y) } }`, one input ends up in the
//! other. This only looks at the words, because the code of a macro is not complete before
//! somebody uses it.

use std::collections::{HashMap, HashSet};

use crate::macro_words::{Words, is_input};
use crate::std_methods::{can_change_by_name, only_looks_at};
use crate::{Kind, Place, Project};

const ASSIGNS: &[&str] = &[
    "=", "+=", "*=", "|=", "^=", "<<=", "-=", "/=", "%=", "&=", ">>=",
];

/// What a macro can do with its inputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MacroInputs {
    /// It changes one of them, as `$x = 1`, `$x.push(1)` and `f(&mut $x)` do. This is about
    /// numbers, so a `write!($x, ..)` is not one of them.
    pub are_changed: bool,
    /// It calls a method on one of them that we do not know, as `$x.refill()` does.
    pub can_change: bool,
    /// Something from a block or other code that it gets can end up somewhere else, as in
    /// `$x.push($b)`. It is `false` if the macro only runs the code, or gets none.
    pub are_mixed: bool,
}

impl MacroInputs {
    fn or(self, other: MacroInputs) -> MacroInputs {
        MacroInputs {
            are_changed: self.are_changed || other.are_changed,
            can_change: self.can_change || other.can_change,
            are_mixed: self.are_mixed || other.are_mixed,
        }
    }
}

/// The same for every `macro_rules` that does something with them.
#[derive(Debug, Default)]
pub(crate) struct AllMacroInputs(HashMap<Place, MacroInputs>);

impl AllMacroInputs {
    pub fn of(project: &Project) -> Self {
        let mut all = HashMap::new();
        // Who gives an input to the macros with this name.
        let mut users: HashMap<&str, Vec<(&str, Place)>> = HashMap::new();
        let mut todo = Vec::new();
        let own: HashSet<&str> = project.all_macros().map(|(name, _)| name).collect();
        let is_own = |name: &str| own.contains(name);
        let libraries = project.libraries();
        for (name, places) in project.all_macros() {
            for &at in places {
                let tree = &project.file(at.file).tree;
                let tokens = tree.tokens(tree.node(at.node).span).iter();
                let words = Words::new(tokens.map(|&token| tree.text(token)).collect());
                let mut inputs = MacroInputs {
                    are_changed: false,
                    can_change: false,
                    are_mixed: !words
                        .arms()
                        .iter()
                        .all(|arm| arm.only_run_code(libraries, is_own)),
                };
                let is_one = |&at: &usize| is_input(words.all[at]);
                for input in (0..words.all.len()).filter(is_one) {
                    let (is_changed, can_change) = changes(&words, input);
                    inputs.are_changed |= is_changed;
                    inputs.can_change |= can_change;
                    if let Some(used) = words.given_to(input) {
                        users.entry(used).or_default().push((name, at));
                    }
                }
                if inputs != MacroInputs::default() {
                    todo.push((name, inputs));
                }
                all.insert(at, inputs);
            }
        }
        for places in users.values_mut() {
            places.dedup();
        }
        // `add_all!($x, $y)` in a macro does what `add_all` does.
        while let Some((name, does)) = todo.pop() {
            for &(user, at) in users.get(name).into_iter().flatten() {
                if let Some(inputs) = all.get_mut(&at)
                    && inputs.or(does) != *inputs
                {
                    *inputs = inputs.or(does);
                    todo.push((user, *inputs));
                }
            }
        }
        AllMacroInputs(all)
    }

    /// For a call such as `add!(x, y)`. A macro of a library does nothing that we know of.
    pub fn at(&self, project: &Project, call: Place) -> MacroInputs {
        let Kind::Macro { path, .. } = *project.file(call.file).tree.kind(call.node) else {
            return MacroInputs::default();
        };
        let all = project.macro_definitions(Place { node: path, ..call });
        let all = all.iter().filter_map(|at| self.0.get(at).copied());
        all.fold(MacroInputs::default(), MacroInputs::or)
    }
}

/// Whether the input at this place gets another value, and whether it can get one if somebody has
/// to be sure.
fn changes(words: &Words, at: usize) -> (bool, bool) {
    if let [.., "&", "mut"] = words.all[..at] {
        return (true, true);
    }
    let mut next = at + 1;
    // Goes along `$x.name[0]`.
    loop {
        next = match words.all.get(next..).unwrap_or_default() {
            [".", method, "(", ..] => {
                return (can_change_by_name(method), !only_looks_at(None, method));
            }
            [".", _, ..] => next + 2,
            ["[", ..] => words.partner(next) + 1,
            [word, ..] => return (ASSIGNS.contains(word), ASSIGNS.contains(word)),
            [] => return (false, false),
        }
    }
}
