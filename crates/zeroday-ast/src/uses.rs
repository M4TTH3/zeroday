//! Finds what uses a library or module.

use std::collections::HashSet;

use crate::names::Written;
use crate::{File, FileId, Kind, NodeId, Place, Project};

impl Project {
    /// Every name in a file that uses a library or module.
    ///
    /// Both the name in the code and what it stands for count. After
    /// `pub use axum::Json` in `web`, `crate::web::Json` uses `web` and `axum`.
    /// What comes in through an import is only given at the import.
    pub fn uses_of(&self, file: FileId, module: &str) -> Vec<NodeId> {
        let tree = &self.file(file).tree;
        let names = &self.file(file).names;
        let nodes = tree.inside(tree.root());
        let mut uses: Vec<NodeId> = nodes
            .filter(|&node| self.is_use(Place { file, node }, module))
            .collect();
        let imports: HashSet<&str> = uses
            .iter()
            .filter(|&&id| is_import(tree.kind(id)))
            .flat_map(|&id| names.written(id))
            .map(|written| written.name)
            .collect();
        uses.retain(|&node| {
            let at = Place { file, node };
            let is_known = |import: &str| imports.contains(import);
            !names
                .written(node)
                .any(|written| self.import_of(at, written).is_some_and(is_known))
        });
        uses
    }

    /// Whether a name uses something in a module.
    pub(crate) fn is_use(&self, at: Place, module: &str) -> bool {
        let File { tree, names, .. } = self.file(at.file);
        let is_in = |name: &str| self.name_starts_with(name, module);
        let is_certain = || {
            let mut certain = names.certain(at.node).iter();
            certain.any(|name| is_in(name)) || self.is_written_in(at, module)
        };
        let segments = match tree.kind(at.node) {
            Kind::Import { path, .. } => path,
            Kind::Path { segments, .. } | Kind::NamedType { segments, .. } => segments,
            _ => return false,
        };
        let mut brings = names.brings.get(&at.node).into_iter().flatten();
        if brings.any(|name| is_in(name)) {
            return true;
        }
        let mut globals = names.globals(at.node).iter();
        if !is_certain() && !globals.any(|name| is_in(name)) {
            return false;
        }
        let words: Vec<&str> = segments.iter().map(|&part| tree.text(part)).collect();
        let words = match &words[..] {
            ["Self", ..] => return false,
            ["self", rest @ ..] => rest.join("::"),
            all => all.join("::"),
        };
        // In `load()` after `use crate::db::*`, or next to `load`, nobody wrote
        // `crate::db`.
        let is_left_out = |name: &str| {
            let start = name.strip_suffix(&*words);
            let start = start.and_then(|start| start.strip_suffix("::"));
            start.is_some_and(is_in)
        };
        if self.is_word_in_attribute(at) || names.written(at.node).any(|w| is_left_out(w.name)) {
            return false;
        }
        let mut globals = names.globals(at.node).iter();
        is_certain() || globals.any(|name| is_in(name) && !is_left_out(name))
    }

    /// Whether a name is for something in a module, the way the file has it. For a call or a
    /// macro, this is about the name of what it calls.
    pub fn is_written_in(&self, at: Place, module: &str) -> bool {
        let File { tree, names, .. } = self.file(at.file);
        let node = tree.name_node(at.node);
        // After `use super::*`, the imports around the module count like its own. But something
        // else can have the same name, so there has to be only one meaning.
        let is_from_around = |star: &str| {
            let names = names.globals(node);
            let is_in = |name: &String| self.name_starts_with(name, module);
            self.is_in(at, star) && !names.is_empty() && names.iter().all(is_in)
        };
        let mut written = names.written(node);
        written.any(|written| {
            self.name_starts_with(written.name, module) || written.star.is_some_and(is_from_around)
        })
    }

    /// The part of a written name that comes from an import in the file.
    fn import_of<'n>(&self, at: Place, written: Written<'n>) -> Option<&'n str> {
        let File { tree, names, .. } = self.file(at.file);
        if written.star.is_some() {
            return written.star;
        }
        let (Kind::Path { segments, .. } | Kind::NamedType { segments, .. }) = tree.kind(at.node)
        else {
            return None;
        };
        if !names.is_through_import(at.node) {
            return None;
        }
        let mut rest = segments.iter().skip(1).rev().map(|&part| tree.text(part));
        rest.try_fold(written.name, |name, part| {
            name.strip_suffix(part)?.strip_suffix("::")
        })
    }

    /// Whether this is a word such as the `default` in `#[serde(default)]`, which
    /// only means something to that attribute.
    pub fn is_word_in_attribute(&self, at: Place) -> bool {
        let File { tree, names, .. } = self.file(at.file);
        let is_attribute = |id| matches!(tree.kind(id), Kind::Attribute { .. });
        !is_import(tree.kind(at.node))
            && names.globals(at.node).iter().all(|n| !n.contains("::"))
            && tree.around(at.node).any(is_attribute)
    }
}

fn is_import(kind: &Kind) -> bool {
    matches!(kind, Kind::Import { .. })
}
