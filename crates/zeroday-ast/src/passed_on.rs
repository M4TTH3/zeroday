//! The other names that things have after a `pub use`.

use std::collections::{HashMap, HashSet};

use crate::{Kind, Project};

/// How many other names to keep. Real projects have a few thousand at most.
const MAX_NAMES: usize = 200_000;

/// The real full names of what a module passes on. The key is its other name, without what
/// `crate` stands for.
///
/// After `pub use db::User` in `lib.rs`, `User` is `my_app::db::User`.
#[derive(Debug, Default)]
pub struct PassedOn(HashMap<String, HashSet<String>>);

impl PassedOn {
    pub fn of(project: &Project) -> Self {
        let mut found = Found::default();
        for (_, file) in project.files() {
            let is_public = |&id: &_| {
                matches!(file.tree.kind(id), Kind::Import { .. }) && file.tree.marks(id).public
            };
            for id in file.tree.nodes().filter(is_public) {
                let Kind::Import { path, alias, star } = file.tree.kind(id) else {
                    continue;
                };
                let inner = file.names.module_at(&file.tree, id);
                let inner = inner.map(|index| file.names.module_name(index));
                let modules: Vec<&str> = match inner {
                    Some(name) => vec![name],
                    None => file.modules.iter().map(String::as_str).collect(),
                };
                let name = alias.or(path.last().copied());
                let name = name.map_or("", |name| file.tree.text(name));
                let targets = file.names.globals(id);
                for module in modules {
                    let targets = targets.iter().map(String::as_str);
                    if *star {
                        found.stars.entry(module).or_default().extend(targets);
                    } else {
                        let named = targets.map(|target| (name, target));
                        found.named.entry(module).or_default().extend(named);
                    }
                }
            }
        }
        for name in project.defined_names() {
            if let Some((module, name)) = name.rsplit_once("::") {
                found.defined.entry(module).or_default().push(name);
            }
        }
        found.all(project)
    }

    /// Whether `wanted` is another name for `full_name`.
    pub fn is_same(&self, full_name: &str, wanted: &str) -> bool {
        let ends = wanted.match_indices("::").map(|(end, _)| end);
        !self.0.is_empty()
            && ends.chain([wanted.len()]).any(|end| {
                let (start, rest) = wanted.split_at(end);
                let real = full_name.strip_suffix(rest);
                real.is_some_and(|real| {
                    let names = self.0.get(start);
                    names.is_some_and(|names| names.contains(real))
                })
            })
    }
}

/// What is in each module, by its full name.
#[derive(Default)]
struct Found<'a> {
    /// The new name, and what it stands for.
    named: HashMap<&'a str, Vec<(&'a str, &'a str)>>,
    /// The modules it passes everything on of.
    stars: HashMap<&'a str, Vec<&'a str>>,
    defined: HashMap<&'a str, Vec<&'a str>>,
}

impl Found<'_> {
    fn all(&self, project: &Project) -> PassedOn {
        let mut all: HashMap<String, HashSet<String>> = HashMap::new();
        let mut left = MAX_NAMES;
        let modules: HashSet<&str> = self
            .named
            .keys()
            .chain(self.stars.keys())
            .copied()
            .collect();
        for start in modules {
            let mut add = |name: &str, target: String| {
                let other = format!("{start}::{name}");
                let other = project.without_root(&other);
                if let Some(other) = other.filter(|_| left > 0) {
                    left -= 1;
                    all.entry(other.to_owned()).or_default().insert(target);
                }
            };
            let mut seen = HashSet::from([start]);
            let mut todo = vec![start];
            while let Some(module) = todo.pop() {
                for (name, target) in self.named.get(module).into_iter().flatten() {
                    add(name, (*target).to_owned());
                }
                // The names of its own things are the real ones.
                let defined = self.defined.get(module).filter(|_| module != start);
                for name in defined.into_iter().flatten() {
                    add(name, format!("{module}::{name}"));
                }
                let stars = self.stars.get(module).into_iter().flatten();
                todo.extend(stars.copied().filter(|star| seen.insert(star)));
            }
        }
        PassedOn(all)
    }
}
