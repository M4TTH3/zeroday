//! Where a project uses a macro that a library file of the user is about.
//!
//! What such a file says can hide a bug, so here a name that only may be the right one is not
//! enough.

use std::collections::HashMap;
use std::sync::Arc;

use crate::steps::Difference;
use crate::{FileId, Kind, MacroMeaning, Place, Project, macro_name};

/// Every use of a macro that somebody described with
/// [`Library::macro_means`](crate::Library::macro_means).
pub(crate) type MeantMacros = HashMap<Place, Arc<MacroMeaning>>;

impl Project {
    /// What the user says that the macro in this call stands for. `None` if the call has other inputs
    /// than they say.
    pub fn your_meaning(&self, call: Place) -> Option<&MacroMeaning> {
        // This is without threads, see `Project::in_macros`.
        let find = || {
            let files = self.libraries().yours().iter();
            let meanings = files.flat_map(|file| file.macros());
            let uses = meanings.flat_map(|meaning| {
                let name = meaning.name.trim_end_matches('!');
                let uses = self.uses_of_macro(name).into_iter();
                let uses = uses.filter(|&call| self.fits(meaning, call));
                uses.map(|call| (call, meaning.clone()))
            });
            uses.collect()
        };
        let all: &MeantMacros = self.meant_macros.get_or_init(find);
        all.get(&call).map(|meaning| &**meaning)
    }

    /// What the macro in this call stands for, as the user or we say. See [`Libraries::meaning_of`]
    /// for the [`Difference`].
    pub fn macro_meaning(&self, call: Place) -> Option<(&MacroMeaning, Option<Difference>)> {
        if let Some(yours) = self.your_meaning(call) {
            return Some((yours, None));
        }
        let file = self.file(call.file);
        let Kind::Macro { path, .. } = *file.tree.kind(call.node) else {
            return None;
        };
        self.libraries().meaning_of(macro_name(self, file, path)?)
    }

    /// Whether a macro has the inputs here that somebody described.
    pub fn fits(&self, meaning: &MacroMeaning, call: Place) -> bool {
        let tree = &self.file(call.file).tree;
        let code = tree.call(call.node);
        code.is_some_and(|code| meaning.inputs_of(tree, code.args).is_some())
    }

    /// Every use of a macro that is surely the one with this full name. The name has no `!`.
    pub fn uses_of_macro(&self, name: &str) -> Vec<Place> {
        let is_own = name.starts_with("crate::") || self.is_own(name);
        let last = name.rsplit("::").next().unwrap_or(name);
        // A `clean!` is the closest `macro_rules! clean` above it, whatever else has that name. So
        // for one of your own, there can only be this one.
        let is_this = |own: &[Place]| match own {
            [only] => {
                let names = self.names_of_macro(last, *only);
                !names.is_empty() && names.iter().all(|own| self.is_exactly(own, name))
            }
            _ => false,
        };
        let is_this = is_this(self.macros(last));
        let imports = match is_own {
            true => Vec::new(),
            false => macro_imports(self),
        };
        let mut found = Vec::new();
        for (file, code) in self.files() {
            for node in code.tree.nodes() {
                if !code.tree.call(node).is_some_and(|call| call.is_macro()) {
                    continue;
                }
                let place = Place { file, node };
                let here = code.tree.node(code.tree.name_node(node)).span;
                let here = code.tree.text(here);
                let has_rival = || !here.contains("::") && !self.macros(here).is_empty();
                let is_short = || here == last && self.full_names(place) == [last];
                let is_it = match self.is_exactly_named(place, name) {
                    true => is_this || !has_rival(),
                    false if is_own => is_this && is_short(),
                    false => is_short() && !has_rival() && comes_from(self, &imports, file, name),
                };
                if is_it {
                    found.push(place);
                }
            }
        }
        found
    }
}

/// An `extern crate log` with a `#[macro_use]`.
struct MacroImport<'a> {
    at: Place,
    package: &'a str,
    /// Those in `#[macro_use(info, warn)]`, or `None` for all.
    only: Option<Vec<&'a str>>,
}

fn macro_imports(project: &Project) -> Vec<MacroImport<'_>> {
    let mut found = Vec::new();
    for (file, code) in project.files() {
        let tree = &code.tree;
        for node in tree.nodes() {
            let Kind::Import { path, .. } = tree.kind(node) else {
                continue;
            };
            let Some(&package) = path.first() else {
                continue;
            };
            let only = tree.extra(node).iter().find_map(|&id| match tree.kind(id) {
                Kind::Attribute { path, .. } if tree.text(tree.node(*path).span) == "macro_use" => {
                    let words = tree.tokens(tree.node(id).span).iter();
                    let words = words.map(|&token| tree.text(token));
                    let words = words.skip_while(|&word| word != "macro_use").skip(1);
                    let names = words.filter(|word| word.starts_with(char::is_alphabetic));
                    Some(names.collect::<Vec<_>>())
                }
                _ => None,
            });
            if let Some(only) = only {
                found.push(MacroImport {
                    at: Place { file, node },
                    package: tree.text(package),
                    only: (!only.is_empty()).then_some(only),
                });
            }
        }
    }
    found
}

/// Whether a short macro name in a file is the one of a library, such as `log::info`. So its
/// package has to be the only one with macros for everybody. Rust only takes that line in the file
/// where a program or library starts.
fn comes_from(project: &Project, imports: &[MacroImport], file: FileId, name: &str) -> bool {
    let Some((package, last)) = name.split_once("::") else {
        return false;
    };
    let is_it = |import: &MacroImport| {
        import.package == package
            && project.is_always_there(import.at)
            && import.only.as_ref().is_none_or(|only| only.contains(&last))
    };
    let starts = project.starts_of(file);
    !last.contains("::")
        && !starts.is_empty()
        && starts.iter().all(|&start| {
            let here = imports.iter().filter(|import| import.at.file == start);
            let mut here = here.peekable();
            here.peek().is_some() && here.all(is_it)
        })
}
