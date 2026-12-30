//! Which pieces of code with a `#[cfg]` are compiled together.

use std::cell::RefCell;

use crate::{NodeId, Tree};

/// For `#[cfg(unix)] a(); #[cfg(not(unix))] b();`, after which other pieces each one can come,
/// and at the end which ones can be the last. The pieces count from 1, and 0 is the code before
/// all of them. `None` if nobody can say.
pub fn together(tree: &Tree, pieces: &[NodeId]) -> Option<Vec<Vec<usize>>> {
    /// With more, there are too many ways. Real code has two or three.
    const MAX_PIECES: usize = 8;
    const MAX_OPTIONS: usize = 6;

    if !(2..=MAX_PIECES).contains(&pieces.len()) {
        return None;
    }
    let options: RefCell<Vec<(String, Option<String>)>> = RefCell::default();
    for &piece in pieces {
        tree.is_built(piece, &|name, value| {
            let option = (name.to_owned(), value.map(str::to_owned));
            let mut options = options.borrow_mut();
            if options.len() <= MAX_OPTIONS && !options.contains(&option) {
                options.push(option);
            }
            None
        });
    }
    let options = options.into_inner();
    if options.len() > MAX_OPTIONS {
        return None;
    }
    let around = tree.node(pieces[0]).parent?;
    let mut after = vec![Vec::new(); pieces.len() + 1];
    // Every way to turn the options on and off.
    for chosen in 0..1_usize << options.len() {
        let ask = |name: &str, value: Option<&str>| {
            let is_it =
                |(own, other): &(String, Option<String>)| own == name && other.as_deref() == value;
            let index = options.iter().position(is_it)?;
            Some(chosen >> index & 1 == 1)
        };
        // Here it is about builds that have the code around them.
        if !tree.is_built(around, &ask)? {
            continue;
        }
        let is_there = pieces.iter().map(|&piece| tree.is_built(piece, &ask));
        let is_there: Vec<bool> = is_there.collect::<Option<_>>()?;
        let mut last = 0;
        let there = (0..pieces.len()).filter(|&piece| is_there[piece]);
        for next in there.chain([pieces.len()]) {
            if !after[next].contains(&last) {
                after[next].push(last);
            }
            last = next + 1;
        }
    }
    Some(after)
}
