//! Where a project uses a macro that a library file of the user is about.
//!
//! What such a file says can hide a bug, so here a name that only may be the right one is not
//! enough.

use std::collections::HashMap;
use std::sync::Arc;

use crate::steps::Difference;
use crate::{
    Effect, FileId, Kind, MacroMeaning, NodeId, Place, Project, can_be_several, macro_name,
};

/// Every use of a macro that somebody described with
/// [`Library::macro_means`](crate::Library::macro_means).
pub(crate) type MeantMacros = HashMap<Place, Meant>;

/// What the user says about one use of a macro.
#[derive(Debug)]
pub(crate) enum Meant {
    Code(Arc<MacroMeaning>),
    /// Two entries do not say the same, because the macro has two names.
    Unclear,
    /// An entry such as `.call("billing::check!", passes_nothing_on())`.
    Call,
}

impl Project {
    /// What the user says that the macro in this call stands for. `None` if the call has other inputs
    /// than they say, and if they say two things about it. Nobody knows which one is right then.
    pub fn your_meaning(&self, call: Place) -> Option<&MacroMeaning> {
        match self.meant_macros().get(&call)? {
            Meant::Code(meaning) => Some(meaning),
            Meant::Unclear | Meant::Call => None,
        }
    }

    /// Whether the user says for any name of this macro what it stands for.
    pub fn has_your_meaning(&self, call: Place) -> bool {
        let meant = self.meant_macros().get(&call);
        matches!(meant, Some(Meant::Code(_) | Meant::Unclear))
    }

    fn meant_macros(&self) -> &MeantMacros {
        // This is without threads, see `Project::in_macros`.
        self.meant_macros.get_or_init(|| {
            let mut all = MeantMacros::new();
            let files = || self.libraries().yours().iter();
            for meaning in files().flat_map(|file| file.macros()) {
                let uses = self.uses_of_macro(meaning.name.trim_end_matches('!'));
                for call in uses
                    .into_iter()
                    .filter(|&call| !self.has_others(meaning, call))
                {
                    let code = || Meant::Code(meaning.clone());
                    let meant = all.entry(call).or_insert_with(code);
                    if !matches!(meant, Meant::Code(known) if known.says_the_same(meaning)) {
                        *meant = Meant::Unclear;
                    }
                }
            }
            // With `--strict`, there can be nothing left of an entry.
            let calls = files().flat_map(|file| file.described());
            let calls = calls.filter(|call| call.effect != Effect::default());
            for name in calls.filter_map(|call| call.name.strip_suffix('!')) {
                for call in self.uses_of_macro(name) {
                    let meant = all.entry(call);
                    meant
                        .and_modify(|meant| match meant {
                            Meant::Code(_) => *meant = Meant::Unclear,
                            Meant::Unclear | Meant::Call => {}
                        })
                        .or_insert(Meant::Call);
                }
            }
            all
        })
    }

    /// Whether a macro that the user described can keep an input or give it away. `None` if they did
    /// not describe it.
    pub(crate) fn your_macro_takes(&self, call: Place, input: NodeId) -> Option<bool> {
        let meaning = self.your_meaning(call)?;
        let tree = &self.file(call.file).tree;
        let code = meaning.code(tree.language()?).ok()?;
        Some(meaning.takes(tree, tree.call(call.node)?.args, input, code))
    }

    /// What the macro in this call stands for, as the user or we say. The
    /// [`Difference`] is for ours, where the two readers of the steps do not agree yet.
    pub fn macro_meaning(&self, call: Place) -> Option<(&MacroMeaning, Option<Difference>)> {
        match self.meant_macros().get(&call) {
            Some(Meant::Code(yours)) => return Some((yours, None)),
            // What we say does not count then.
            Some(Meant::Unclear | Meant::Call) => return None,
            None => {}
        }
        let file = self.file(call.file);
        let Kind::Macro { path, .. } = *file.tree.kind(call.node) else {
            return None;
        };
        self.libraries().meaning_of(macro_name(self, file, path)?)
    }

    /// Whether a macro surely has other inputs here than somebody described.
    pub fn has_others(&self, meaning: &MacroMeaning, call: Place) -> bool {
        let tree = &self.file(call.file).tree;
        let args = tree.call(call.node).map_or(&[][..], |code| code.args);
        meaning.inputs_of(tree, args).is_none() && !can_be_several(tree, args)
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
