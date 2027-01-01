//! What ends a function early.

use crate::{CallFact, File, Kind, NodeId, Place, Project};

/// How a function ends, or how some code is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum ExitKind {
    /// With the last value in it, or after the last line.
    End,
    /// With `return`.
    Return,
    /// With an error, as in `x?`, `bail!(..)` and `return Err(x)`, or with `Err(x)` as the last
    /// value.
    Error,
    /// With `panic!` and the like, or because the program ends. Not for code that can also
    /// panic, such as `x.unwrap()`.
    Panic,
    /// With a `break`. This ends a loop or a block, and no function.
    Break,
    /// With a `continue` for a loop further outside. This ends no function either.
    Continue,
}

/// How a call or macro ends the function that it is in, and whether it always does that.
/// `assert!(x)` only does it if `x` is false. `None` if the function goes on, as far as we know.
pub fn ends(project: &Project, at: Place) -> Option<(ExitKind, bool)> {
    let file = project.file(at.file);
    match *file.tree.kind(at.node) {
        Kind::Macro { path, .. } => {
            if let Some((meaning, _)) = project.macro_meaning(at) {
                return meaning.code(file.tree.language()?).ok()?.ends();
            }
            let effect = project
                .libraries()
                .of_macro(macro_name(project, file, path)?);
            let all = [
                (CallFact::Panics, ExitKind::Panic),
                (CallFact::Fails, ExitKind::Error),
            ];
            let how = all.into_iter().find(|(fact, _)| effect.is(*fact))?;
            Some((how.1, true))
        }
        Kind::Call { callee, .. } => {
            let names = file.names.globals(callee);
            let is_end = |name: &&String| {
                matches!(
                    &***name,
                    "libc::_exit"
                        | "libc::abort"
                        | "libc::exit"
                        | "std::hint::unreachable_unchecked"
                        | "std::panic::panic_any"
                        | "std::panic::resume_unwind"
                        | "std::process::abort"
                        | "std::process::exit"
                )
            };
            let end = names.iter().find(is_end);
            // After `use axum::routing::*`, it can also be `axum::routing::std::process::exit`.
            let is_sure = end.is_some_and(|end| names.iter().all(|name| fits_end(name, end)));
            (is_sure || never_comes_back(project, at)).then_some((ExitKind::Panic, true))
        }
        Kind::MethodCall { .. } => never_comes_back(project, at).then_some((ExitKind::Panic, true)),
        _ => None,
    }
}

/// Whether a full name ends with another one.
pub fn fits_end(full: &str, end: &str) -> bool {
    let before = full.strip_suffix(end);
    before.is_some_and(|before| before.is_empty() || before.ends_with("::"))
}

/// Whether a call goes to a function of your own with `-> !`.
fn never_comes_back(project: &Project, call: Place) -> bool {
    let functions = project.calls().named_targets(project, call);
    let is_it = |function: &Place| {
        let tree = &project.file(function.file).tree;
        let Kind::Function { result, .. } = *tree.kind(function.node) else {
            return false;
        };
        result.is_some_and(|result| tree.text(tree.node(result).span) == "!")
    };
    !functions.is_empty() && functions.iter().all(is_it)
}

/// Both of them wait for several things, and run one of their branches. They have a grammar of their
/// own, so no library file can say what they do.
const SELECT: &[&str] = &["select", "select_biased"];

/// Whether this is a `select!`, which waits for several things and runs one of its branches.
pub fn is_select(project: &Project, place: Place) -> bool {
    let file = project.file(place.file);
    match *file.tree.kind(place.node) {
        Kind::Macro { path, .. } => is_named_select(project, file, path),
        _ => false,
    }
}

/// The same for the name of a macro.
pub(crate) fn is_named_select(project: &Project, file: &File, path: NodeId) -> bool {
    macro_name(project, file, path).is_some_and(is_select_name)
}

/// Whether the last name of a macro is that of a `select!`. This does not ask if the project has one
/// of its own, so somebody has to know that it is from a library.
pub fn is_select_name(name: &str) -> bool {
    SELECT.contains(&name)
}

/// Whether the code of a macro with this name can be that of a `select!`. This is for whoever reads a
/// file, because then nobody knows yet where the name is from.
pub fn can_be_select(written: &str) -> bool {
    SELECT.iter().any(|name| written.ends_with(name))
}

impl Project {
    /// The same as [`Tree::branch_values`](crate::Tree::branch_values), and for a `select!` the value
    /// of each branch.
    pub fn last_values(&self, code: Place) -> Vec<NodeId> {
        let tree = &self.file(code.file).tree;
        let mut found = Vec::new();
        let mut todo = tree.branch_values(code.node);
        todo.reverse();
        while let Some(node) = todo.pop() {
            let Kind::Macro { args, .. } = tree.kind(node) else {
                found.push(node);
                continue;
            };
            if args.is_empty() || !is_select(self, Place { node, ..code }) {
                found.push(node);
                continue;
            }
            for &branch in args.iter().rev() {
                // `x = load() => x` looks like an `if` to us.
                let value = match *tree.kind(branch) {
                    Kind::If { then, .. } => then,
                    _ => branch,
                };
                todo.extend(tree.branch_values(value).into_iter().rev());
            }
        }
        found
    }
}

/// What a macro is called in its library, also after `use log::info as say`.
/// `None` for one of the project's own, because that can do anything.
pub fn macro_name<'a>(project: &'a Project, file: &'a File, path: NodeId) -> Option<&'a str> {
    let written = file.tree.text(file.tree.kind(path).name()?);
    let names = file.names.globals(path);
    let full = names.first().map_or(written, |name| name);
    let (owner, name) = full.rsplit_once("::").unwrap_or(("", full));
    let is_same = |other: &String| other.rsplit("::").next() == Some(name);
    let effect = project.libraries().of_macro(name);
    let is_from_std = effect.is(CallFact::OnlyFromStd);
    (project.macros(name).is_empty()
        && names.iter().all(is_same)
        && (!is_from_std || matches!(owner, "" | "alloc" | "core" | "std")))
    .then_some(name)
}
