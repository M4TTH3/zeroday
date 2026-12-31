//! Which pieces of code with a `#[cfg]` are compiled together.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use crate::condition::{Ask, NOTHING_KNOWN};
use crate::kept::Kept;
use crate::project::{FileId, Place, Project};
use crate::{NodeId, Tree};

/// An option such as `unix` or `feature = "web"`.
type Switch = (String, Option<String>);

fn switch(name: &str, value: Option<&str>) -> Switch {
    match (name, value) {
        // Two ways to say the same.
        ("target_family", Some(family @ ("unix" | "windows"))) => (family.to_owned(), None),
        _ => (name.to_owned(), value.map(str::to_owned)),
    }
}

/// Whether an option is about the computer, so it is the same for every package.
fn is_of_computer(name: &str) -> bool {
    matches!(name, "panic" | "unix" | "windows") || name.starts_with("target_")
}

/// Whether there can be a build with exactly these options on and off. No computer has both Linux
/// and Windows.
fn is_possible(switches: &[Switch], is_on: impl Fn(usize) -> bool) -> bool {
    /// Options with one value at a time.
    const ONE_VALUE: &[&str] = &[
        "panic",
        "target_arch",
        "target_endian",
        "target_env",
        "target_os",
        "target_pointer_width",
        "target_vendor",
    ];
    const APPLE: &[&str] = &["ios", "macos", "tvos", "visionos", "watchos"];
    const OTHER_UNIX: &[&str] = &[
        "android",
        "dragonfly",
        "emscripten",
        "freebsd",
        "fuchsia",
        "haiku",
        "illumos",
        "linux",
        "netbsd",
        "openbsd",
        "redox",
        "solaris",
    ];

    let state = |name: &str, value: Option<&str>| {
        let is_it = |(own, other): &Switch| own == name && other.as_deref() == value;
        switches.iter().position(is_it).map(&is_on)
    };
    let mut one_value: HashMap<&str, &str> = HashMap::new();
    for (number, (name, value)) in switches.iter().enumerate() {
        if let Some(value) = value
            && ONE_VALUE.contains(&name.as_str())
            && is_on(number)
            && one_value.insert(name, value).is_some()
        {
            return false;
        }
    }
    let (unix, windows) = (state("unix", None), state("windows", None));
    if unix == Some(true) && windows == Some(true) {
        return false;
    }
    let is_apple = one_value
        .get("target_vendor")
        .map(|&vendor| vendor == "apple");
    if is_apple == Some(true) && (unix == Some(false) || windows == Some(true)) {
        return false;
    }
    let Some(system) = one_value.get("target_os") else {
        // `windows` is the same as `target_os = "windows"`.
        return windows != Some(true) || state("target_os", Some("windows")) != Some(false);
    };
    let (is_unix, is_windows) = match *system {
        "windows" => (false, true),
        "none" | "uefi" | "unknown" | "wasi" => (false, false),
        other if APPLE.contains(&other) || OTHER_UNIX.contains(&other) => (true, false),
        _ => return true,
    };
    let is_of_apple = APPLE.contains(system);
    unix.is_none_or(|unix| unix == is_unix)
        && windows.is_none_or(|windows| windows == is_windows)
        && is_apple.is_none_or(|is_apple| is_apple == is_of_apple)
        && (!is_of_apple || state("target_vendor", Some("apple")) != Some(false))
}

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
    let options: RefCell<Vec<Switch>> = RefCell::default();
    for &piece in pieces {
        tree.is_built(piece, &|name, value| {
            let option = switch(name, value);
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
        let is_on = |index: usize| chosen >> index & 1 == 1;
        if !is_possible(&options, is_on) {
            continue;
        }
        let ask = |name: &str, value: Option<&str>| {
            let wanted = switch(name, value);
            Some(is_on(options.iter().position(|own| *own == wanted)?))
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

/// All code with the same conditions around it: the file, the smallest `#[cfg]`, and whether
/// it is a test.
type When = (FileId, Option<usize>, bool);

/// The conditions of some code by themselves.
#[derive(Debug)]
struct Alone {
    /// All options that they ask for, in order.
    options: Vec<Switch>,
    /// Whether some build has the code.
    is_possible: Option<bool>,
}

/// What we found out about conditions, for all code that has the same ones.
#[derive(Debug, Default)]
pub(crate) struct Builds {
    alone: Kept<When, Arc<Alone>>,
    /// Only for pairs that have something to do with each other.
    pairs: Kept<(When, When), Option<bool>>,
}

impl Project {
    /// Whether some build has both pieces of code. `None` if nobody can say, for example because
    /// they are in a macro of yours that can add a condition.
    pub fn are_together(&self, one: Place, other: Place) -> Option<bool> {
        if self.is_in_every_build(one) && self.is_in_every_build(other) {
            return Some(true);
        }
        let when = |at: Place| {
            let tree = &self.file(at.file).tree;
            (at.file, tree.choice_around(at.node), tree.is_test(at.node))
        };
        let key = (when(one), when(other));
        let alone = |at, when| self.builds.alone.get(when, || Arc::new(self.alone(at)));
        let (first, second) = (alone(one, key.0), alone(other, key.1));
        if first.is_possible == Some(false) || second.is_possible == Some(false) {
            return Some(false);
        }
        // Two different features say nothing about each other. The system does, because `unix`
        // and `target_os` are about the same.
        let is_shared = |option: &Switch| second.options.binary_search(option).is_ok();
        let has_system = |of: &Alone| of.options.iter().any(|(name, _)| is_of_computer(name));
        let is_linked =
            first.options.iter().any(is_shared) || has_system(&first) && has_system(&second);
        match is_linked {
            true => self
                .builds
                .pairs
                .get(key, || self.find_together(one, other)),
            false => (first.is_possible == second.is_possible)
                .then_some(first.is_possible)
                .flatten(),
        }
    }

    fn is_in_every_build(&self, at: Place) -> bool {
        let file = self.file(at.file);
        !file.is_conditional && file.tree.is_built(at.node, NOTHING_KNOWN) == Some(true)
    }

    fn alone(&self, at: Place) -> Alone {
        let mut options = self
            .options_of(at, None, &|name, value| switch(name, value))
            .0;
        options.sort();
        Alone {
            is_possible: self.find_together(at, at),
            options,
        }
    }

    /// The options that the conditions of some code ask for, and whether it is built if all of
    /// them have this answer.
    fn options_of(
        &self,
        at: Place,
        answer: Option<bool>,
        named: &dyn Fn(&str, Option<&str>) -> Switch,
    ) -> (Vec<Switch>, Option<bool>) {
        const MAX_OPTIONS: usize = 64;

        let found: RefCell<Vec<Switch>> = RefCell::default();
        let is_built = self.is_built(at, &|name, value| {
            let option = named(name, value);
            let mut found = found.borrow_mut();
            if found.len() < MAX_OPTIONS && !found.contains(&option) {
                found.push(option);
            }
            answer
        });
        (found.into_inner(), is_built)
    }

    /// Tries all ways to turn the options on and off that two pieces of code ask for.
    fn find_together(&self, one: Place, other: Place) -> Option<bool> {
        /// With more, there are too many ways.
        const MAX_TRIED: usize = 8;

        let (first, second) = (self.file(one.file), self.file(other.file));
        let mut own = first.packages.iter();
        let is_one_package = own.any(|package| second.packages.contains(package));
        let is_one_crate = first.is_in_one_crate_with(second);
        let is_the_same = |name: &str| match name {
            // For tests in `tests/` and in `main.rs`, the library is built without its own.
            "test" => is_one_crate,
            // A feature can be on in one package and off in another.
            _ => is_one_package || is_of_computer(name),
        };
        let of_one: &dyn Fn(&str, Option<&str>) -> Switch = &|name, value| switch(name, value);
        let of_other: &dyn Fn(&str, Option<&str>) -> Switch = &|name, value| match is_the_same(name)
        {
            true => switch(name, value),
            false => switch(&format!("other {name}"), value),
        };
        let options = |answer| {
            let (one, is_there) = self.options_of(one, answer, of_one);
            let (other, is_other_there) = self.options_of(other, answer, of_other);
            (one, other, (is_there, is_other_there))
        };
        // Most conditions only want something to be on.
        let (mut all, more, are_there) = options(Some(true));
        all.extend(more);
        all.sort();
        all.dedup();
        if are_there == (Some(true), Some(true)) && is_possible(&all, |_| true) {
            return Some(true);
        }
        // What both ask for says the most.
        let (mut tried, others, _) = options(None);
        tried.sort_by_key(|option| !others.contains(option) && !is_of_computer(&option.0));
        let new = others.into_iter().filter(|option| !tried.contains(option));
        let mut new: Vec<Switch> = new.collect();
        new.sort_by_key(|option| !is_of_computer(&option.0));
        tried.extend(new);
        tried.truncate(MAX_TRIED);
        let mut is_clear = true;
        for chosen in 0..1_usize << tried.len() {
            let is_on = |index: usize| chosen >> index & 1 == 1;
            if !is_possible(&tried, is_on) {
                continue;
            }
            let is_built = |at: Place, named: &dyn Fn(&str, Option<&str>) -> Switch| {
                let ask: Ask = &|name, value| {
                    let wanted = named(name, value);
                    Some(is_on(tried.iter().position(|own| *own == wanted)?))
                };
                self.is_built(at, ask)
            };
            match (is_built(one, of_one), is_built(other, of_other)) {
                (Some(true), Some(true)) => return Some(true),
                (Some(false), _) | (_, Some(false)) => {}
                _ => is_clear = false,
            }
        }
        is_clear.then_some(false)
    }
}
