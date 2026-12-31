//! Which imports are only in some builds, such as `#[cfg(windows)] use win::open;`.

use std::collections::{HashMap, HashSet};

use crate::calls::MAX_COMPARED;
use crate::condition::NOTHING_KNOWN;
use crate::project::{File, FileId, Place, Project};
use crate::{Kind, NodeId};

/// One `use`. A list in brackets has one for each name.
#[derive(Debug)]
struct Import {
    at: Place,
    /// The full names of what it brings, or of the module before a `*`.
    from: Vec<String>,
}

/// The imports of one module by what they are called there. Those with a `*` have no name.
type ByName = HashMap<Option<String>, Vec<Import>>;

#[derive(Debug, Default)]
pub(crate) struct Imported {
    /// All imports of each module that has one with a `#[cfg]`, by the full name of the module.
    modules: HashMap<String, ByName>,
    /// Every name that an import gives to something, such as the `b` in `use a as b;`.
    given: HashSet<String>,
}

impl Imported {
    pub fn of(files: &[File]) -> Self {
        let mut all: HashMap<String, ByName> = HashMap::new();
        for file in files {
            if !file.is_conditional && !file.tree.has_conditions() {
                continue;
            }
            for node in imports(file) {
                if file.is_conditional || file.tree.is_built(node, NOTHING_KNOWN) != Some(true) {
                    let modules = modules_at(file, node);
                    all.extend(modules.map(|module| (module.to_owned(), ByName::new())));
                }
            }
        }
        if all.is_empty() {
            return Imported::default();
        }
        let mut given = HashSet::new();
        // A module can be one file for Windows and another one for Linux, so look at all.
        for (index, file) in files.iter().enumerate() {
            for node in imports(file) {
                let Kind::Import { path, alias, star } = file.tree.kind(node) else {
                    continue;
                };
                given.extend(alias.map(|name| file.tree.text(name).to_owned()));
                let name = alias.or(path.last().copied()).filter(|_| !star);
                for module in modules_at(file, node) {
                    let Some(by_name) = all.get_mut(module) else {
                        continue;
                    };
                    let name = name.map(|name| file.tree.text(name).to_owned());
                    let file_id = FileId::new(index);
                    by_name.entry(name).or_default().push(Import {
                        at: Place {
                            file: file_id,
                            node,
                        },
                        from: file.names.globals(node).to_vec(),
                    });
                }
            }
        }
        Imported {
            modules: all,
            given,
        }
    }
}

fn imports(file: &File) -> impl Iterator<Item = NodeId> {
    let is_import = |&node: &NodeId| matches!(file.tree.kind(node), Kind::Import { .. });
    file.tree.nodes().filter(is_import)
}

/// The full names of the module that some code is in. A file can be several.
fn modules_at(file: &File, node: NodeId) -> impl Iterator<Item = &str> {
    let inner = file.names.module_at(&file.tree, node);
    let inner = inner.map(|index| file.names.module_name(index));
    let outer = file.modules.iter().map(String::as_str);
    let count = if inner.is_some() { 0 } else { usize::MAX };
    inner.into_iter().chain(outer.take(count))
}

impl Project {
    /// Whether some code can mean a definition with the name that it has. That is not so if no
    /// build has both, or if only the `use` of another build leads there.
    pub fn can_mean(&self, code: Place, definition: Place) -> bool {
        self.are_together(code, definition) != Some(false)
            && !self.is_only_imported_elsewhere(code, definition)
    }

    fn is_only_imported_elsewhere(&self, code: Place, definition: Place) -> bool {
        if self.imported.modules.is_empty() {
            return false;
        }
        let file = self.file(code.file);
        let node = file.tree.name_node(code.node);
        let (Kind::Path { segments, .. } | Kind::NamedType { segments, .. }) = file.tree.kind(node)
        else {
            return false;
        };
        let Some((&last, before)) = segments.split_last() else {
            return false;
        };
        let last = file.tree.text(last);
        // The module that has to have an import, if the definition is somewhere else.
        let modules: Vec<&str> = match before.is_empty() {
            true => modules_at(file, node).collect(),
            false => {
                let written = file.names.written(node);
                let modules = written.filter_map(|written| written.name.rsplit_once("::"));
                modules.map(|(module, _)| module).collect()
            }
        };
        let names = self.file(definition.file).names.globals(definition.node);
        let owners = names.iter().filter_map(|name| name.rsplit_once("::"));
        let owners: Vec<&str> = owners.map(|(owner, _)| owner).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        modules.into_iter().any(|module| {
            let Some(imports) = self.imported.modules.get(module) else {
                return false;
            };
            let of = |name: Option<String>| imports.get(&name).map_or(&[][..], Vec::as_slice);
            let (with_name, with_star) = (of(Some(last.to_owned())), of(None));
            if with_name.len() + with_star.len() > MAX_COMPARED {
                return false;
            }
            let with_name = with_name.iter().map(|import| (import, Some(&names)));
            let with_star = with_star.iter().map(|import| (import, None));
            let mut fitting = with_name.chain(with_star);
            // An import that no build has with the definition never leads there.
            let is_there = |import: &Import| {
                self.are_together(code, import.at) != Some(false)
                    && self.are_together(import.at, definition) != Some(false)
            };
            let is_own = |from: &String| self.is_own(from) || self.is_root(from);
            let last_of = |name: &str| name.rsplit("::").next().map(str::to_owned);
            // `use a::g` never leads to an `f`, or something would have to call it `g`.
            let can_be = |from: &String| {
                let last = last_of(from);
                names.iter().any(|name| last_of(name) == last)
                    || last.is_some_and(|last| self.imported.given.contains(&last))
            };
            let mut leads = false;
            let is_elsewhere = fitting.all(|(import, by_name)| {
                let wanted = by_name.unwrap_or(&owners);
                let mut from = import.from.iter();
                let is_direct = from.any(|from| wanted.contains(&from.as_str()));
                leads |= is_direct;
                // One that is there can lead to the definition through another import.
                let can_be = |from: &String| by_name.is_none() || can_be(from);
                let can_lead =
                    is_direct || import.from.iter().any(|from| is_own(from) && can_be(from));
                !can_lead || !is_there(import)
            });
            leads && is_elsewhere && !owners.contains(&module)
        })
    }
}
