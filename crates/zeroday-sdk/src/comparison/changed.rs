//! Whether a value can be another one between a comparison and its use.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use zeroday_ast::{NodeId, Order};

use super::Sign;
use super::value::Value;
use crate::Code;
use crate::maximums::{Changes, Effect, Name, Owner};

/// What changes in a function, by the variable. All rules share it, so it has no link to one.
pub(crate) type ChangesIn = HashMap<(String, Option<NodeId>), Vec<Change>>;

/// A place where a variable or a part of it can get another value.
#[derive(Clone, Debug)]
pub(crate) struct Change {
    /// What comes after the variable, such as `.count`.
    field: Vec<String>,
    at: NodeId,
    effect: Effect,
}

fn key(owner: &Owner) -> (String, Option<NodeId>) {
    let created_by = owner.created_by.map(|code| code.place.node);
    (owner.variable.to_owned(), created_by)
}

/// Everything that a function changes.
pub(super) fn all_changes(function: Code<'_>) -> Arc<OnceLock<ChangesIn>> {
    function.sources().changes_in(function.place, || {
        let mut found = ChangesIn::new();
        for (owner, places) in Changes::default().in_function(function).0 {
            let field: Vec<String> = owner.field.iter().map(|&part| part.to_owned()).collect();
            let changes = places.into_iter().map(|(code, effect)| Change {
                field: field.clone(),
                at: code.place.node,
                effect,
            });
            found.entry(key(&owner)).or_default().extend(changes);
        }
        found
    })
}

/// Whether one of the changes is about this value.
pub(super) fn is_about(name: &Name, changes: &OnceLock<ChangesIn>) -> bool {
    changes_of(name, changes).next().is_some()
}

/// Each change of a value, and whether it is about the value itself. For `rows[i].count`, that
/// is not so for a change of `rows` or `i`.
fn changes_of<'c>(
    name: &Name,
    changes: &'c OnceLock<ChangesIn>,
) -> impl Iterator<Item = (&'c Change, bool)> {
    let own = name.owners().filter(|(_, is_all)| *is_all);
    let others = name.owners_of_others().filter(|(_, is_all)| *is_all);
    let owners = own.map(|(owner, _)| (owner, true));
    let owners = owners.chain(others.map(|(owner, _)| (owner, false)));
    owners.flat_map(move |(owner, is_own)| {
        let all = changes.get().and_then(|all| all.get(&key(&owner)));
        let field: Vec<String> = owner.field.iter().map(|&part| part.to_owned()).collect();
        let all = all.into_iter().flatten();
        let all = all.filter(move |change| touches(&change.field, &field));
        all.map(move |change| (change, is_own && change.effect == Effect::Smaller))
    })
}

/// Whether a change of one part of a variable is also one of another part.
fn touches(changed: &[String], value: &[String]) -> bool {
    let is_same = |(changed, value): &(&String, &String)| changed == value;
    let same = changed.iter().zip(value).take_while(is_same).count();
    match (changed.get(same), value.get(same)) {
        // `list[0] = 1` does not change `list.len()`.
        (Some(changed), Some(value)) if value == ".len()" => !changed.starts_with('['),
        // A method can look at any field.
        (Some(_), Some(value)) => value.ends_with(')'),
        _ => true,
    }
}

/// Something that is known since some code ran, and what must not change after that.
pub(super) struct Since<'a> {
    pub code: Code<'a>,
    /// Each has a sign, since `count < MAX` is still so after `count -= 1`.
    pub sides: Vec<(Value<'a>, Sign)>,
}

/// For each of these, whether something can change it before `at` runs.
pub(super) fn are_changed<'a>(all: &[Since<'a>], at: Code<'a>) -> Vec<bool> {
    let Some(function) = at.function() else {
        return vec![true; all.len()];
    };
    let changes = all_changes(function);
    let is_harmless = |since: &Since| {
        let mut names = since.sides.iter().flat_map(|(value, _)| &value.names);
        !names.any(|name| is_about(name, &changes))
    };
    let mut found: Vec<bool> = all.iter().map(|since| !is_harmless(since)).collect();
    if !found.contains(&true) {
        return found;
    }
    let tree = &at.source().tree;
    let mut closure = None;
    for (order, root, node) in at.orders_around() {
        let is_here = |since: &Since| Order::root_of(tree, since.code.place.node) == Some(root);
        let piece = |code: Code| order.piece_of(tree, code.place.node);
        let here = all.iter().filter(|since| is_here(since));
        let marks: HashSet<NodeId> = here.filter_map(|since| piece(since.code)).collect();
        let back = (!marks.is_empty()).then(|| order.back_from(tree, node, &marks));
        let Some(back) = back.flatten() else {
            closure = Some(root);
            continue;
        };
        // Many comparisons are about the same value, so this only looks once for each.
        let mut last: HashMap<(&Name<'a>, bool), Option<u32>> = HashMap::new();
        // The last change of a value, by how many marks are after it.
        let mut last_change = |name, stays_below| {
            let find = || {
                let all = changes_of(name, &changes);
                let harmful = all.filter(|(_, is_smaller)| !(stays_below && *is_smaller));
                let counts = harmful.filter_map(|(change, _)| {
                    let mut around = tree.around(change.at);
                    // A closure can run again after a change in it.
                    match closure.is_some_and(|closure| around.any(|one| one == closure)) {
                        true => Some(0),
                        false => back.marks_after(tree, change.at),
                    }
                });
                counts.min()
            };
            *last.entry((name, stays_below)).or_insert_with(find)
        };
        for (since, is_changed) in all.iter().zip(&mut found) {
            if !*is_changed || !is_here(since) {
                continue;
            }
            let known = back.marks_after(tree, since.code.place.node);
            let mut sides = since.sides.iter().flat_map(|(value, sign)| {
                let is_below = matches!(sign, Sign::Less | Sign::AtMost);
                // In `MAX - count` it is the other way around.
                let stays_below = is_below && value.is_name();
                value.names.iter().map(move |name| (name, stays_below))
            });
            *is_changed = sides.any(|(name, stays_below)| {
                let last = last_change(name, stays_below);
                last.is_some_and(|last| known.is_none_or(|known| last <= known))
            });
        }
        closure = Some(root);
    }
    found
}
