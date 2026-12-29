//! The other names that things have after a `use` or `type`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use crate::{Kind, NodeId, Place, Project};

/// What the modules of a project pass on. After `pub use db::User` in `lib.rs`, `User` is
/// `my_app::db::User`. Without `pub`, only the project itself can use that name.
#[derive(Debug, Default)]
pub struct PassedOn {
    /// By the module and the new name.
    named: HashMap<(String, String), Vec<Target>>,
    /// The modules that a module passes everything on of.
    stars: HashMap<String, Vec<Target>>,
    /// What we already looked up.
    known: RwLock<HashMap<String, Arc<Real>>>,
}

#[derive(Clone, Debug)]
struct Target {
    name: String,
    /// Whether it is `pub` and always compiled, and not only a part of a macro or a test.
    is_sure: bool,
}

/// What a name such as `crate::User::load` is really called.
#[derive(Debug, Default)]
struct Real {
    all: HashSet<String>,
    /// Those that nobody can have added by accident, or to get around a rule.
    sure: HashSet<String>,
}

impl PassedOn {
    pub fn of(project: &Project) -> Self {
        let mut found = PassedOn::default();
        for (id, file) in project.files() {
            for node in file.tree.nodes() {
                let (code, name, star) = match file.tree.kind(node) {
                    Kind::Import { path, alias, star } => {
                        (node, alias.or(path.last().copied()), *star)
                    }
                    // `type Db = db::Database;`
                    Kind::TypeAlias { name, ty, .. } => (*ty, Some(*name), false),
                    _ => continue,
                };
                let inner = file.names.module_at(&file.tree, node);
                let inner = inner.map(|index| file.names.module_name(index));
                let modules: Vec<&str> = match inner {
                    Some(name) => vec![name],
                    None => file.modules.iter().map(String::as_str).collect(),
                };
                let name = name.map_or("", |name| file.tree.text(name));
                let is_public = file.tree.marks(node).public;
                let is_sure = is_public && is_always_there(project, Place { file: id, node });
                for module in modules {
                    let targets = file.names.globals(code).iter().map(|name| Target {
                        name: name.clone(),
                        is_sure,
                    });
                    let all = match star {
                        true => found.stars.entry(module.to_owned()).or_default(),
                        false => {
                            let key = (module.to_owned(), name.to_owned());
                            found.named.entry(key).or_default()
                        }
                    };
                    all.extend(targets);
                }
            }
        }
        found
    }

    /// Whether `wanted` is another name for `full_name`. It has no `crate::` in front.
    pub fn is_same(&self, project: &Project, full_name: &str, wanted: &str) -> bool {
        self.real(project, wanted)
            .is_some_and(|real| real.all.contains(full_name))
    }

    /// The same, but only if it cannot be anything else.
    pub fn is_surely_same(&self, project: &Project, full_name: &str, wanted: &str) -> bool {
        self.real(project, wanted)
            .is_some_and(|real| real.sure.contains(full_name))
    }

    fn real(&self, project: &Project, wanted: &str) -> Option<Arc<Real>> {
        if self.named.is_empty() && self.stars.is_empty() {
            return None;
        }
        let known = self.known.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(real) = known.get(wanted) {
            return Some(Arc::clone(real));
        }
        drop(known);
        let real = Arc::new(self.look_up(project, wanted));
        let mut known = self.known.write().unwrap_or_else(PoisonError::into_inner);
        known.insert(wanted.to_owned(), Arc::clone(&real));
        Some(real)
    }

    fn look_up(&self, project: &Project, wanted: &str) -> Real {
        let mut real = Real::default();
        let mut by_root = Vec::new();
        for root in project.roots() {
            let all = self.follow(root, wanted, false);
            let mut defined = all.clone();
            defined.retain(|name| project.is_defined(name));
            by_root.push((root, defined, self.follow(root, wanted, true)));
            real.all.extend(all);
        }
        // A second thing with that name can be there by accident, or to get around a rule.
        // So this has to be the only one, or at least the only one in its package.
        let everything: HashSet<&String> = by_root.iter().flat_map(|(_, all, _)| all).collect();
        for (root, defined, sure) in &by_root {
            let is_from_here = |name: &String| {
                let rest = name.strip_prefix(root);
                rest.is_some_and(|rest| rest.starts_with("::"))
            };
            let mut only = defined
                .iter()
                .filter(|name| everything.len() == 1 || defined.len() == 1 && is_from_here(name));
            real.sure
                .extend(only.next().filter(|name| sure.contains(*name)).cloned());
        }
        real
    }

    /// Every full name that `wanted` can have in the package `root`.
    fn follow(&self, root: &str, wanted: &str, only_sure: bool) -> HashSet<String> {
        let mut found = HashSet::from([root.to_owned()]);
        for part in wanted.split("::") {
            let mut next = HashSet::new();
            let start = found.iter().map(|module| (module.clone(), part.to_owned()));
            let mut todo: Vec<(String, String)> = start.collect();
            while let Some(at) = todo.pop() {
                let full = format!("{}::{}", at.0, at.1);
                if !next.insert(full) {
                    continue;
                }
                let named = self.named.get(&at).into_iter().flatten();
                let named = named.filter(|target| target.is_sure || !only_sure);
                todo.extend(named.filter_map(|target| {
                    let (module, name) = target.name.rsplit_once("::")?;
                    Some((module.to_owned(), name.to_owned()))
                }));
                let stars = self.stars.get(&at.0).into_iter().flatten();
                let stars = stars.filter(|target| target.is_sure || !only_sure);
                todo.extend(stars.map(|target| (target.name.clone(), at.1.clone())));
            }
            found = next;
        }
        found
    }
}

/// Whether some code is part of every program, whatever it is compiled for.
fn is_always_there(project: &Project, at: Place) -> bool {
    let file = project.file(at.file);
    let tree = &file.tree;
    let is_optional = |id: NodeId| {
        let is_macro = match tree.kind(id) {
            Kind::Macro { .. } => true,
            Kind::Other { name, .. } => *name == "macro_rules",
            _ => false,
        };
        is_macro || tree.is_conditional(id)
    };
    let mut around = std::iter::once(at.node).chain(tree.around(at.node));
    !file.is_conditional && !file.is_test(at.node) && !around.any(is_optional)
}
