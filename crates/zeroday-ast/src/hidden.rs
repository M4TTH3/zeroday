//! Finds code that runs without a sign of it at the place where it matters.
//!
//! In `fn load(name: SafeName)`, some other code made the name, and in `name == other` an
//! `eq` runs. A macro such as `make_parser!(SafeName);` can write functions that nobody sees.

use std::collections::{HashMap, HashSet};

use crate::project::{File, Place, Project};
use crate::{Kind, NodeId, Tree, std_names};

/// The hidden code of a project, by the names that lead to it.
#[derive(Debug, Default)]
pub struct Hidden {
    /// The functions of each type and trait, by its full name.
    owned: HashMap<String, Vec<Place>>,
    /// The functions that write down a new value of a struct or convert one, by its full name.
    makers: HashMap<String, Vec<Place>>,
    outside: HashMap<String, Vec<Place>>,
    /// The names of fields, traits and other names of types that stand for a function, as in
    /// `type Check = fn(&str) -> bool`.
    callable: HashSet<String>,
}

impl Hidden {
    pub(crate) fn of(project: &Project) -> Self {
        let mut hidden = Hidden::default();
        for (name, place) in project.definitions() {
            let kind = project.file(place.file).tree.kind(place.node);
            if let Some((owner, _)) = name.rsplit_once("::")
                && matches!(kind, Kind::Function { .. })
            {
                add(&mut hidden.owned, owner, place);
            }
        }
        // One file at a time, because rayon could start work here that waits for this result.
        let mut all_types = Vec::new();
        for (id, file) in project.files() {
            all_types.extend(types(file));
            for (ty, node) in makers(project, file) {
                add(&mut hidden.makers, ty, Place { file: id, node });
            }
            for (word, node) in outside(file) {
                add(&mut hidden.outside, word, Place { file: id, node });
            }
        }
        // One of them can stand for another one.
        loop {
            let before = hidden.callable.len();
            let callable = all_types.iter().filter(|(_, words)| {
                let mut words = words.iter();
                words.any(|word| hidden.is_function_type(word))
            });
            let names: Vec<_> = callable.map(|(name, _)| (*name).to_owned()).collect();
            hidden.callable.extend(names);
            if hidden.callable.len() == before {
                return hidden;
            }
        }
    }

    /// Whether a word in a type, or the name of a field, stands for a function.
    pub fn is_function_type(&self, word: &str) -> bool {
        matches!(word, "fn" | "Fn" | "FnMut" | "FnOnce") || self.callable.contains(word)
    }

    /// The functions that decide what is in a type of the project, and those of an operator or
    /// a conversion, such as `eq` or `as_ref`.
    pub fn functions(&self, project: &Project, ty: &str) -> Vec<Place> {
        let owned = self.owned.get(ty).into_iter().flatten();
        let mut found: Vec<Place> = owned
            .filter(|&&at| {
                let tree = &project.file(at.file).tree;
                let file = project.file(at.file);
                gives(project, at, ty)
                    || changes_self(tree, at.node)
                    || operator(file, at.node).is_some()
            })
            .chain(self.makers.get(ty).into_iter().flatten())
            .copied()
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Where a name is in code that is in no function: in constants, in `macro_rules`, in a
    /// `#[derive(..)]`, and in macros such as `make_parser!(Name);`. Also in macros in
    /// functions that nobody could read. [`crate::Calls`] has no calls in there.
    pub fn outside_functions(&self, name: &str) -> &[Place] {
        self.outside.get(name).map_or(&[], Vec::as_slice)
    }
}

fn add(all: &mut HashMap<String, Vec<Place>>, name: &str, place: Place) {
    match all.get_mut(name) {
        Some(places) => places.push(place),
        None => {
            all.insert(name.to_owned(), vec![place]);
        }
    }
}

/// The functions in a file that write down a new value of a struct, as in `Name(text)` or
/// `Name { text }`, and those in something like `impl From<Name> for String`. Has each once,
/// with the full name of the struct. Tests do not count.
fn makers<'p>(project: &Project, file: &'p File) -> HashSet<(&'p str, NodeId)> {
    let File { tree, names, .. } = file;
    let mut found = HashSet::new();
    for id in tree.nodes() {
        let written = match tree.kind(id) {
            Kind::New { ty, .. } => *ty,
            Kind::Path { .. } => id,
            Kind::Function { .. } => {
                let types = operator(file, id).map(|interface| tree.inside(interface).skip(1));
                let types = types.into_iter().flatten().flat_map(|id| names.globals(id));
                found.extend(types.map(|name| (name.as_str(), id)));
                continue;
            }
            _ => continue,
        };
        let is_struct = |name: &&String| {
            project.defined(name).iter().any(|at| {
                let tree = &project.file(at.file).tree;
                let is_case = |&part: &NodeId| matches!(tree.kind(part), Kind::Variant { .. });
                matches!(tree.kind(at.node), Kind::TypeDef { parts, .. } if !parts.iter().any(is_case))
            })
        };
        let mut structs = names.globals(written).iter().filter(is_struct).peekable();
        // A pattern takes a value apart, and `make_parser!(Name)` has the name of the type.
        let parent = tree.node(id).parent.map(|parent| tree.kind(parent));
        let is_other = matches!(parent, Some(Kind::Pattern { .. } | Kind::Macro { .. }));
        if is_other || structs.peek().is_none() {
            continue;
        }
        let is_function = |&id: &NodeId| matches!(tree.kind(id), Kind::Function { .. });
        if let Some(function) = tree.around(id).find(is_function)
            && !tree.is_test(function)
        {
            found.extend(structs.map(|name| (name.as_str(), function)));
        }
    }
    found
}

/// Each word outside of the functions of a file, with the node that has it.
fn outside(file: &File) -> Vec<(&str, NodeId)> {
    let tree = &file.tree;
    let mut nodes = file.names.macros().to_vec();
    nodes.extend(file.unread.iter().map(|unread| tree.node_at(unread.span)));
    let mut derived = Vec::new();
    let mut open = vec![tree.root()];
    while let Some(id) = open.pop() {
        match tree.kind(id) {
            Kind::Global { .. } | Kind::Macro { .. } => nodes.push(id),
            Kind::TypeDef { .. } => derived.extend(tree.derived(id)),
            Kind::File { .. }
            | Kind::Module { .. }
            | Kind::Impl { .. }
            | Kind::Interface { .. } => tree.each_child(id, &mut |id| open.push(id)),
            _ => {}
        }
    }
    // Some unread parts are the whole file.
    nodes.retain(|&id| id != tree.root());
    let is_attribute = |&id: &NodeId| matches!(tree.kind(id), Kind::Attribute { .. });
    let derived = derived.into_iter();
    let derived = derived.filter_map(|name| Some((name, tree.around(name).find(is_attribute)?)));
    let nodes = nodes.into_iter().map(|id| (id, id)).chain(derived);
    let is_word = |word: &str| word.starts_with(|c: char| c == '_' || c.is_alphabetic());
    let mut words: Vec<(&str, NodeId)> = Vec::new();
    for (part, id) in nodes {
        let tokens = tree.tokens(tree.node(part).span).iter();
        let found = tokens.map(|&token| tree.text(token));
        words.extend(found.filter(|word| is_word(word)).map(|word| (word, id)));
    }
    words.sort_unstable();
    words.dedup();
    words
}

/// Whether the result of a function is or has a type, also behind the name of another type.
fn gives(project: &Project, function: Place, ty: &str) -> bool {
    let kind = project.file(function.file).tree.kind(function.node);
    let Kind::Function {
        result: Some(result),
        ..
    } = kind
    else {
        return false;
    };
    let mut seen = HashSet::new();
    let mut open = vec![Place {
        node: *result,
        ..function
    }];
    while let Some(next) = open.pop() {
        let File { tree, names, .. } = project.file(next.file);
        for name in tree.inside(next.node).flat_map(|id| names.globals(id)) {
            // `Self::Output` can be anything.
            let rest = name.strip_prefix(ty);
            if rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::")) {
                return true;
            }
            for &at in project.defined(name) {
                if let Kind::TypeAlias { ty, .. } = project.file(at.file).tree.kind(at.node)
                    && seen.insert(at)
                {
                    open.push(Place { node: *ty, ..at });
                }
            }
        }
    }
    false
}

/// Whether a method starts with `&mut self`.
fn changes_self(tree: &Tree, method: NodeId) -> bool {
    let Kind::Function { params, .. } = tree.kind(method) else {
        return false;
    };
    params.first().is_some_and(|&first| {
        let tokens = tree.tokens(tree.node(first).span).iter();
        let words: Vec<&str> = tokens.map(|&token| tree.text(token)).collect();
        words.starts_with(&["&"]) && words.ends_with(&["mut", "self"])
    })
}

/// The trait of a method, if it is one for an operator or a conversion of Rust, such as
/// `PartialEq` or `AsRef`.
fn operator(file: &File, method: NodeId) -> Option<NodeId> {
    let File { tree, names, .. } = file;
    let mut around = tree.around(method);
    let interface = around.find_map(|id| match tree.kind(id) {
        Kind::Impl { interface, .. } => Some(*interface),
        _ => None,
    });
    let interface = interface.flatten()?;
    let mut names = names.globals(interface).iter();
    let is_one = names.any(|name| {
        let name = std_names::usual(name);
        let mut parts = name.split("::");
        parts.next() == Some("std")
            && match parts.next() {
                Some("borrow" | "cmp" | "convert" | "hash" | "iter" | "ops" | "string") => true,
                Some("fmt") => parts.next() == Some("Display"),
                _ => false,
            }
    });
    is_one.then_some(interface)
}

/// The names of fields, traits and other names of types in a file, with the words in the type
/// that each stands for.
fn types(file: &File) -> Vec<(&str, Vec<&str>)> {
    let tree = &file.tree;
    let words = |span| {
        let tokens = tree.tokens(span).iter().map(|&token| tree.text(token));
        tokens.filter(|word| *word == "fn" || word.starts_with(char::is_uppercase))
    };
    let all = tree.nodes().filter_map(|id| match tree.kind(id) {
        Kind::TypeAlias { name, ty, .. }
        | Kind::FieldDef {
            name: Some(name),
            ty,
        } => {
            let words = words(tree.node(*ty).span).collect();
            Some((tree.text(*name), words))
        }
        // Up to the body, as in `trait Check: Fn(&str) -> bool {`.
        Kind::Interface { name, .. } => {
            let start = words(tree.node(id).span).take_while(|word| *word != "fn");
            Some((tree.text(*name), start.skip(1).collect()))
        }
        _ => None,
    });
    all.filter(|(_, words): &(&str, Vec<&str>)| !words.is_empty())
        .collect()
}
