//! Which methods a call can go to if only their name says so.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Calls, MAX_TARGETS, trait_of};
use crate::project::{File, FileId, Project};
use crate::{Kind, NodeId};

/// The packages of one or more files. Code that can use one of them can also use what
/// is in them.
pub(super) type Homes<'a> = Vec<&'a [Option<usize>]>;

/// How many inputs a method has without `self`, or a call. `None` if a `#[cfg]` can
/// change that.
pub(super) type Count = Option<usize>;

/// Counts the inputs of a method or the arguments of a call.
pub(super) fn count(file: &File, items: &[NodeId]) -> Count {
    let is_plain = items.iter().all(|&item| file.tree.extra(item).is_empty());
    is_plain.then_some(items.len())
}

/// The project's own methods, by number.
#[derive(Default)]
pub(super) struct Methods<'a> {
    /// By their name, and by where they are and how many inputs they have.
    pub by_name: HashMap<&'a str, HashMap<(Homes<'a>, Count), Vec<usize>>>,
}

/// Where a call can go if no method of the project has the type in its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Others {
    /// Nowhere. It is a method of a library.
    Nothing,
    /// To those that the project adds to these types or to all types, if a trait that the file
    /// knows has them. `None` for a type of a library if we cannot tell which one.
    Added(Option<Vec<String>>),
    /// To all with its name.
    Any,
}

/// What the list of methods depends on.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Question<'a> {
    pub name: &'a str,
    /// The packages of the file with the call.
    pub packages: &'a [Option<usize>],
    /// The number of arguments.
    pub args: Count,
    pub others: Others,
}

/// Finds the methods with the name of a call. A project can have thousands of files that call
/// one of thousands of methods called `get`, so nothing here looks at all of them for each file.
pub(super) struct SameName<'a> {
    project: &'a Project,
    methods: &'a Methods<'a>,
    /// The number of each list in [`Calls::same_name`], or `None` if there are too many methods.
    /// The file only matters if the methods are from traits.
    lists: HashMap<(Question<'a>, Option<FileId>), Option<usize>>,
    /// The methods for a question, by the last name of their trait.
    by_trait: HashMap<Question<'a>, BTreeMap<&'a str, Vec<usize>>>,
    visible: HashMap<FileId, Visible<'a>>,
}

impl<'a> SameName<'a> {
    pub fn new(project: &'a Project, methods: &'a Methods<'a>) -> Self {
        SameName {
            project,
            methods,
            lists: HashMap::new(),
            by_trait: HashMap::new(),
            visible: HashMap::new(),
        }
    }

    /// The number of the list for a call in a file. `None` if there are too many methods.
    pub fn list(
        &mut self,
        calls: &mut Calls,
        question: Question<'a>,
        file: FileId,
    ) -> Option<usize> {
        let from_traits = matches!(question.others, Others::Added(_));
        let key = (question, from_traits.then_some(file));
        if let Some(&list) = self.lists.get(&key) {
            return list;
        }
        let mut same: Vec<usize> = match &key.0.others {
            Others::Nothing => Vec::new(),
            Others::Any => self.all(&key.0).take(MAX_TARGETS + 1).collect(),
            Others::Added(types) => {
                if !self.by_trait.contains_key(&key.0) {
                    let by_trait = self.by_trait(calls, &key.0, types.as_deref());
                    self.by_trait.insert(key.0.clone(), by_trait);
                }
                let project = self.project;
                let visible = self.visible.entry(file);
                let visible = visible.or_insert_with(|| Visible::of(project, project.file(file)));
                let traits = self.by_trait[&key.0].iter();
                let known = traits.filter(|(name, _)| visible.has(name));
                let methods = known.flat_map(|(_, methods)| methods).copied();
                methods.take(MAX_TARGETS + 1).collect()
            }
        };
        same.sort_unstable();
        let list = (same.len() <= MAX_TARGETS).then(|| {
            calls.same_name.push(same);
            calls.same_name.len() - 1
        });
        self.lists.insert(key, list);
        list
    }

    /// The methods with this name that fit the call and that its package can use.
    fn all(&self, question: &Question<'a>) -> impl Iterator<Item = usize> {
        let Question { packages, args, .. } = *question;
        let reach = &self.project.reach;
        let is_open = move |homes: &Homes| homes.iter().any(|to| reach.is_open(packages, to));
        let has_count = move |other: Count| args.is_none() || other.is_none() || other == args;
        let same = self.methods.by_name.get(question.name);
        let same = same.into_iter().flatten();
        let same = same.filter(move |((homes, count), _)| is_open(homes) && has_count(*count));
        same.flat_map(|(_, same)| same).copied()
    }

    /// Those that are from a trait which one of these types can have, or any type of others.
    fn by_trait(
        &self,
        calls: &Calls,
        question: &Question<'a>,
        types: Option<&[String]>,
    ) -> BTreeMap<&'a str, Vec<usize>> {
        let mut found: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for method in self.all(question) {
            let place = calls.functions[method].place;
            let Some(name) = trait_of(self.project.file(place.file), place.node) else {
                continue;
            };
            let is_for = |added: &HashSet<String>| match types {
                Some(types) => types.iter().any(|ty| Calls::is_one_of(added, ty)),
                None => !calls.only_for_own.contains(&method),
            };
            // A macro can write an `impl` that nobody sees.
            if calls.added_to.get(&method).is_some_and(is_for) || self.project.is_in_a_macro(name) {
                let same = found.entry(name).or_default();
                // With more, it is too many in each file.
                if same.len() <= MAX_TARGETS {
                    same.push(method);
                }
            }
        }
        found
    }
}

/// The traits that the code in a file can use. A method of any other trait cannot be called
/// there if the type is known.
#[derive(Default)]
struct Visible<'a> {
    /// The last names of all imports and of the traits in the file.
    names: HashSet<&'a str>,
    /// Whether it has a `use a::*` for a module of the project in another file.
    is_open: bool,
}

impl<'a> Visible<'a> {
    fn of(project: &'a Project, file: &'a File) -> Self {
        let tree = &file.tree;
        let mut visible = Visible::default();
        for id in tree.nodes() {
            match tree.kind(id) {
                Kind::Interface { name, .. } => {
                    visible.names.insert(tree.text(*name));
                }
                Kind::Import { star: true, .. } => {
                    let modules = file.names.globals(id);
                    let is_here = |name: &String| {
                        let mut inner = file.names.module_names();
                        file.modules.contains(name) || inner.any(|inner| inner == name)
                    };
                    let mut others = modules.iter().filter(|name| !is_here(name));
                    let is_own = |module: &String| project.is_own(&format!("{module}::*"));
                    visible.is_open |= modules.is_empty() || others.any(is_own);
                }
                Kind::Import { path, .. } => {
                    visible
                        .names
                        .extend(path.last().map(|&name| tree.text(name)));
                }
                _ => {}
            }
        }
        visible
    }

    fn has(&self, name: &str) -> bool {
        self.is_open || self.names.contains(name)
    }
}
