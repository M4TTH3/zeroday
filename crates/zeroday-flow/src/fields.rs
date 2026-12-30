//! Which part of a value something is about, such as the `name` in `user.name`.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{File, Kind, NodeId, Place, Project, Tree, is_text_or_list};

use crate::library;

/// How many names a path can have. After that, it is about everything below.
const MAX_PARTS: usize = 3;

/// The longest tuple that is taken apart.
const MAX_TUPLE: usize = 16;

/// One step into a value, such as `.name` or `.0`. The number of a [`Known`] part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Part(u32);

/// The way from a value to a part of it, such as `.user.name`. An empty one is the
/// value itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Path {
    parts: [Part; MAX_PARTS],
    len: u8,
    /// Whether it is about something in there, but we do not know what.
    is_vague: bool,
    /// Whether it is about what comes out if somebody calls the value, as in `run(name)`.
    is_answer: bool,
}

impl Path {
    /// The value itself.
    pub const WHOLE: Path = Path {
        parts: [Part(0); MAX_PARTS],
        len: 0,
        is_vague: false,
        is_answer: false,
    };

    /// Comes after all others when they are sorted.
    pub const LAST: Path = Path {
        parts: [Part(u32::MAX); MAX_PARTS],
        len: u8::MAX,
        is_vague: true,
        is_answer: true,
    };

    /// Something in a value.
    pub const VAGUE: Path = Path {
        is_vague: true,
        ..Path::WHOLE
    };

    /// What comes out of a function.
    pub const ANSWER: Path = Path {
        is_answer: true,
        ..Path::WHOLE
    };

    pub fn of(part: Part) -> Path {
        let mut path = Path::WHOLE;
        path.parts[0] = part;
        path.len = 1;
        path
    }

    pub fn is_vague(&self) -> bool {
        self.is_vague
    }

    pub fn is_answer(&self) -> bool {
        self.is_answer
    }

    /// The first few parts, with everything in there.
    pub fn first(self, count: usize) -> Path {
        if self.parts().len() <= count {
            return self;
        }
        let first = self.parts().iter().take(count);
        let first = first.fold(Path::WHOLE, |path, &part| path.then(Path::of(part)));
        Path {
            is_vague: true,
            is_answer: self.is_answer,
            ..first
        }
    }

    /// Replaces the last parts.
    pub fn ending_with(mut self, last: &[Part]) -> Path {
        let start = usize::from(self.len).saturating_sub(last.len());
        for (place, &part) in self.parts[start..].iter_mut().zip(last) {
            *place = part;
        }
        self
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts[..usize::from(self.len)]
    }

    /// Goes further into the value.
    pub fn then(mut self, next: Path) -> Path {
        self.is_answer |= next.is_answer;
        for &part in next.parts() {
            if self.is_vague {
                return self;
            }
            match self.parts.get_mut(usize::from(self.len)) {
                Some(place) => {
                    *place = part;
                    self.len += 1;
                }
                None => self.is_vague = true,
            }
        }
        self.is_vague |= next.is_vague;
        self
    }

    /// Everything at this place, for where something is written.
    pub fn all_of_it(self) -> Path {
        Path {
            is_vague: false,
            is_answer: false,
            ..self
        }
    }

    fn after(&self, count: usize) -> Path {
        let mut rest = Path::WHOLE;
        for &part in &self.parts()[count..] {
            rest = rest.then(Path::of(part));
        }
        rest.is_vague = self.is_vague;
        rest.is_answer = self.is_answer;
        rest
    }
}

/// What a part of a value has to do with the one that is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Meeting {
    /// They are about different parts.
    Apart,
    /// One is in the other. Has what is left of the way to the first one, and of the way
    /// to the one that is read. Both are vague if we cannot tell.
    Together(Path, Path),
}

/// A name, with the ones next to it.
struct Known {
    name: u32,
    /// The number of a set of names that belong to the same type. Two of those are never
    /// the same place.
    siblings: u32,
}

/// The names of all fields in the project.
#[derive(Default)]
pub struct Fields {
    names: HashMap<String, u32>,
    parts: Vec<Known>,
    siblings: Vec<HashSet<u32>>,
    /// The part for a name if we do not know the type, by the number of the name.
    plain: Vec<Part>,
    /// The names that only some types have next to each other.
    unsure: HashSet<u32>,
    /// The parts of each type, by its full name. That can also be a case of an enum.
    types: HashMap<String, HashMap<u32, Part>>,
    /// The full names of all cases of enums.
    cases: HashSet<String>,
    /// For tuples of each length, the parts.
    tuples: Vec<Vec<Part>>,
    /// Types that turn into something else by themselves, by their full names. That is
    /// what `Deref`, `Future` and `Iterator` do.
    changing: HashSet<String>,
    /// Types with a `PartialEq` that somebody wrote, by their full names.
    comparing: HashSet<String>,
    /// Whether one of those is also for a type of others, as in `name == "a"`.
    compares_others: bool,
}

/// How many names to compare to find out which ones are always together. Large projects
/// need about 20,000.
const MAX_COMPARED: usize = 500_000;

/// Traits that make one value out of another without a call that we can see.
const CHANGING: &[&str] = &[
    "Deref",
    "DerefMut",
    "Future",
    "Index",
    "IndexMut",
    "IntoFuture",
    "IntoIterator",
    "Iterator",
    "Stream",
];

/// Traits that do the same with a method. Somebody can derive them with a library.
const DERIVED: &[&str] = &["AsMut", "AsRef", "Borrow", "BorrowMut", "Into"];

impl Fields {
    pub fn of(project: &Project) -> Self {
        let files: Vec<_> = project.files().collect();
        let found = files.par_iter().map(|(_, file)| Found::in_file(file));
        let found: Vec<Found> = found.collect();
        let mut fields = Fields::default();
        // Number 0 is for names that nobody has.
        fields.siblings.push(HashSet::new());
        fields.parts.push(Known {
            name: 0,
            siblings: 0,
        });
        fields.plain.push(Part(0));
        fields.names.insert(String::new(), 0);
        for length in 0..=MAX_TUPLE {
            let names = (0..length).map(|number| number.to_string());
            let names: BTreeSet<u32> = names.map(|name| fields.name(&name)).collect();
            // In the order of the numbers.
            let parts: BTreeMap<u32, Part> = fields.new_type(&names).into_iter().collect();
            fields.tuples.push(parts.into_values().collect());
        }
        let mut types: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut unions: HashSet<&str> = HashSet::new();
        for file in &found {
            fields.changing.extend(file.changing.iter().cloned());
            fields.comparing.extend(file.comparing.iter().cloned());
            unions.extend(file.unions.iter().map(String::as_str));
            for name in &file.used {
                fields.name(name);
            }
            for (ty, names) in &file.types {
                let known = types.entry(ty).or_default();
                known.extend(names.iter().map(String::as_str));
            }
            fields.cases.extend(file.cases.iter().cloned());
        }
        let (cases, types): (Vec<_>, Vec<_>) = types
            .into_iter()
            .partition(|(ty, _)| fields.cases.contains(*ty));
        // A macro that we do not run is about the types that somebody gives to it.
        let given = OnceCell::new();
        let own = || {
            let given = given.get_or_init(|| given_to_macros(project));
            let last = |ty: &str| ty.rsplit("::").next().unwrap_or(ty).to_owned();
            let own = project.own_types();
            own.filter(move |ty| given.contains(&last(ty)))
                .map(str::to_owned)
        };
        if found.iter().any(|file| file.changes_any) {
            fields.changing.extend(own());
        }
        if found.iter().any(|file| file.compares_any) {
            fields.comparing.extend(own());
        }
        // One of the two is always yours, so `impl PartialEq<str> for Name` is not about two
        // texts.
        let is_plain = |ty: &str| is_text_or_list(ty) || library::cannot_hold_text(ty);
        fields.compares_others = found.iter().any(|file| {
            let mut types = file.comparing.iter();
            file.compares_unknown
                || types.any(|ty| !project.is_own(ty) && !library::cannot_hold_text(ty))
        });
        for (ty, names) in types {
            let names: BTreeSet<u32> = names.into_iter().map(|name| fields.name(name)).collect();
            let parts = match unions.contains(ty) {
                // All fields are at the same place, so none is next to another.
                true => {
                    let alone = names.into_iter();
                    let alone = alone.map(|name| fields.new_type(&BTreeSet::from([name])));
                    alone.flatten().collect()
                }
                false => fields.new_type(&names),
            };
            fields.types.insert(ty.to_owned(), parts);
        }
        fields.follow_aliases(project);
        fields.comparing.retain(|ty| !is_plain(ty));
        fields.find_plain_ones();
        fields.add_cases(cases);
        fields
    }

    /// Adds the parts of each case, sorted by its full name. A value is only one case at a
    /// time, so `0` in `Shape::Round(x)` is another place than in `Shape::Named(x)`.
    fn add_cases(&mut self, cases: Vec<(&str, BTreeSet<&str>)>) {
        let owner = |case: &str| case.rsplit_once("::").map_or(0, |(owner, _)| owner.len());
        for cases in cases.chunk_by(|(a, _), (b, _)| a[..owner(a)] == b[..owner(b)]) {
            let mut names = Vec::new();
            for (case, parts) in cases {
                // A number, because a long name for each part takes too much memory.
                let short = self.name(&case[owner(case)..]);
                for part in parts {
                    let plain = self.name(part);
                    let full = self.name(&format!("{short}::{part}"));
                    names.push((case, plain, full));
                }
            }
            let parts = self.new_type(&names.iter().map(|&(_, _, full)| full).collect());
            for (case, plain, full) in names {
                let known = self.types.entry((*case).to_owned()).or_default();
                known.insert(plain, parts[&full]);
            }
        }
    }

    /// Whether this is the full name of a case of an enum.
    pub fn is_case(&self, name: &str) -> bool {
        self.cases.contains(name)
    }

    /// The number of a name.
    fn name(&mut self, name: &str) -> u32 {
        if let Some(&known) = self.names.get(name) {
            return known;
        }
        let number = self.names.len() as u32;
        self.names.insert(name.to_owned(), number);
        number
    }

    fn new_type(&mut self, names: &BTreeSet<u32>) -> HashMap<u32, Part> {
        let siblings = self.siblings.len() as u32;
        self.siblings.push(names.iter().copied().collect());
        let parts = names
            .iter()
            .map(|&name| (name, self.new_part(name, siblings)));
        parts.collect()
    }

    fn new_part(&mut self, name: u32, siblings: u32) -> Part {
        self.parts.push(Known { name, siblings });
        Part(self.parts.len() as u32 - 1)
    }

    /// Without the type, only names that are next to each other in every type count as
    /// different places.
    fn find_plain_ones(&mut self) {
        // A type with thousands of fields must not have a set for each of them. So these
        // are numbers of sets, and most fields share one.
        let mut common: Vec<Option<u32>> = vec![None; self.names.len()];
        let mut shared: HashMap<(u32, u32), u32> = HashMap::new();
        let mut unsure = HashSet::new();
        let mut left = MAX_COMPARED;
        for number in 0..self.siblings.len() as u32 {
            let names: Vec<u32> = self.siblings[number as usize].iter().copied().collect();
            // `struct Id(u64)` has no second field, and says nothing about pairs.
            for &name in names.iter().filter(|_| names.len() > 1) {
                let Some(known) = common[name as usize] else {
                    common[name as usize] = Some(number);
                    continue;
                };
                let both = shared.entry((known, number));
                let both = *both.or_insert_with(|| {
                    let size = self.siblings[known as usize].len();
                    match left.checked_sub(size) {
                        Some(rest) => {
                            left = rest;
                            self.in_both(known, number)
                        }
                        // Then it is next to nothing for sure.
                        None => 0,
                    }
                });
                let size = |set: u32| self.siblings[set as usize].len();
                if size(both) != size(known) || size(both) != size(number) {
                    unsure.insert(name);
                }
                common[name as usize] = Some(both);
            }
        }
        self.unsure = unsure;
        self.plain.clear();
        for (name, siblings) in common.into_iter().enumerate() {
            let part = self.new_part(name as u32, siblings.unwrap_or(0));
            self.plain.push(part);
        }
    }

    /// The names that are in two sets, as the number of a set.
    fn in_both(&mut self, one: u32, two: u32) -> u32 {
        let (a, b) = (&self.siblings[one as usize], &self.siblings[two as usize]);
        let both: HashSet<u32> = a.intersection(b).copied().collect();
        if both.len() == a.len() {
            return one;
        }
        self.siblings.push(both);
        self.siblings.len() as u32 - 1
    }

    /// The part with a name, in a value of any type.
    pub fn part(&self, name: &str) -> Path {
        match self.names.get(name) {
            Some(&name) => Path::of(self.plain[name as usize]),
            None => Path::VAGUE,
        }
    }

    /// Whether the type decides which other parts are apart from this one.
    pub fn is_unsure(&self, name: &str) -> bool {
        self.names
            .get(name)
            .is_some_and(|name| self.unsure.contains(name))
    }

    /// The part with a name, in one of these types.
    pub fn part_of<'a>(&self, mut types: impl Iterator<Item = &'a String>, name: &str) -> Path {
        let number = self.names.get(name);
        let part = number.and_then(|name| types.find_map(|ty| self.types.get(ty)?.get(name)));
        part.map_or_else(|| self.part(name), |&part| Path::of(part))
    }

    /// After `type A = B`, an `impl` for `A` is one for `B`.
    fn follow_aliases(&mut self, project: &Project) {
        for types in [&mut self.changing, &mut self.comparing] {
            let mut todo: Vec<String> = types.iter().cloned().collect();
            while let Some(name) = todo.pop() {
                for place in project.defined(&name) {
                    let file = project.file(place.file);
                    if let Kind::TypeAlias { ty, .. } = file.tree.kind(place.node) {
                        let real = file.names.globals(*ty).iter();
                        let new = real.filter(|&real| types.insert(real.clone()));
                        todo.extend(new.cloned().collect::<Vec<_>>());
                    }
                }
            }
        }
    }

    /// One part of a tuple with this many. That can also be a `struct Pair(A, B)`.
    pub fn in_tuple(&self, number: usize, length: usize) -> Path {
        // There is no difference between `(a,)` and the first one of more.
        let part = self
            .tuples
            .get(length.max(2))
            .and_then(|parts| parts.get(number));
        part.map_or(Path::VAGUE, |&part| Path::of(part))
    }

    pub fn has_changing_types(&self) -> bool {
        !self.changing.is_empty()
    }

    /// Whether a type turns into something else, as in `(*guard).name`.
    pub fn is_changing(&self, ty: &str) -> bool {
        self.changing.contains(ty)
    }

    /// Whether somebody wrote down what `==` means for a value. Then two different ones
    /// can be equal. If the type is not known, it can be one of those.
    pub fn has_own_equality(&self, project: &Project, value: Place) -> bool {
        let known = self.known_equality(project, value);
        known.unwrap_or(self.compares_others)
    }

    /// The same if we know the type.
    pub fn known_equality(&self, project: &Project, value: Place) -> Option<bool> {
        if self.comparing.is_empty() {
            return Some(false);
        }
        let file = project.file(value.file);
        let mut code = value.node;
        while let Kind::Borrow { value, .. } | Kind::Unary { value, .. } = file.tree.kind(code) {
            code = *value;
        }
        // For `Kind::All`, the type is in the name.
        let names = file.names.globals(file.tree.name_node(code)).iter();
        let mut owners = names.filter_map(|name| name.rsplit_once("::"));
        if owners.any(|(owner, _)| self.comparing.contains(owner)) {
            return Some(true);
        }
        let ty = project.type_of(value);
        let is_literal = matches!(file.tree.kind(code), Kind::Literal(_));
        let is_one = ty.map(|ty| {
            let mut all = ty.with_parts();
            all.any(|ty| self.comparing.contains(&ty.name))
        });
        is_one.or(is_literal.then_some(false))
    }

    /// Whether a way says nothing that the other one does not say too. Without an end,
    /// that one is about everything in there.
    pub fn is_in(&self, inner: Path, outer: Path) -> bool {
        let name = |part: &Part| self.parts[part.0 as usize].name;
        let mut pairs = inner.parts().iter().zip(outer.parts());
        let (length, longer) = (outer.parts().len(), inner.parts().len());
        pairs.all(|(a, b)| name(a) == name(b))
            // A function can do more than what comes out of it.
            && (inner.is_answer || !outer.is_answer)
            && match outer.is_vague {
                true => length <= longer,
                false => length == longer && !inner.is_vague,
            }
    }

    /// Compares the part `held` with the part `read` of the same value.
    pub fn meet(&self, held: Path, read: Path) -> Meeting {
        for (&one, &two) in held.parts().iter().zip(read.parts()) {
            let (one, two) = (&self.parts[one.0 as usize], &self.parts[two.0 as usize]);
            if one.name == two.name && one.name != 0 {
                continue;
            }
            // `guard.name` can also be the `name` of what is in the `guard`. So it is only
            // another part if the type that has the first one has it too.
            return match self.siblings[one.siblings as usize].contains(&two.name) {
                true => Meeting::Apart,
                false => Meeting::Together(Path::VAGUE, Path::VAGUE),
            };
        }
        let shared = held.parts().len().min(read.parts().len());
        let rest = match read.is_vague {
            true => Path::VAGUE,
            false => held.after(shared),
        };
        Meeting::Together(rest, read.after(shared))
    }
}

/// What one file says about fields.
#[derive(Default)]
struct Found {
    /// Names of fields that somebody uses or defines.
    used: BTreeSet<String>,
    /// Each type or case of an enum, with some of its fields.
    types: Vec<(String, Vec<String>)>,
    cases: Vec<String>,
    unions: Vec<String>,
    changing: Vec<String>,
    comparing: Vec<String>,
    /// The same for a type that only a macro knows, as in `impl Deref for $ty`.
    changes_any: bool,
    compares_any: bool,
    /// Whether nobody can tell what such an `impl` is about.
    compares_unknown: bool,
}

impl Found {
    fn in_file(file: &File) -> Self {
        let tree = &file.tree;
        let mut found = Found::default();
        for node in tree.nodes() {
            match tree.kind(node) {
                Kind::Field { name, .. } => {
                    found.used.insert(tree.text(*name).to_owned());
                }
                Kind::TypeDef { parts, .. } => {
                    let names = names_of(tree, parts);
                    let types = file.names.globals(tree.name_node(node)).iter();
                    for &case in parts {
                        found.add_case(tree, types.as_slice(), case);
                    }
                    let start = tree.kind(node).name().map_or(0, |name| name.start);
                    let words = tree.tokens(tree.node(node).span).iter();
                    let before = words.take_while(|word| word.start < start).last();
                    if before.is_some_and(|&word| tree.text(word) == "union") {
                        found.unions.extend(types.clone().cloned());
                    }
                    if derives(tree, node, |name| {
                        CHANGING.contains(&name) || DERIVED.contains(&name)
                    }) {
                        found.changing.extend(types.clone().cloned());
                    }
                    found
                        .types
                        .extend(types.map(|ty| (ty.clone(), names.clone())));
                    found.used.extend(names);
                }
                Kind::New { ty, fields, .. } => {
                    let names = names_of(tree, fields);
                    let types = file.names.globals(*ty).iter();
                    found
                        .types
                        .extend(types.map(|ty| (ty.clone(), names.clone())));
                    found.used.extend(names);
                }
                Kind::Pattern {
                    path: Some(_),
                    parts,
                } => found.used.extend(names_of(tree, parts)),
                Kind::Impl {
                    interface, target, ..
                } => {
                    let Some(interface) = *interface else {
                        continue;
                    };
                    // It can have another name here, as in `use std::ops::Deref as D`.
                    let written = tree.kind(interface).name().map(|name| tree.text(name));
                    let names = file.names.globals(interface).iter();
                    let names = names.filter_map(|name| name.rsplit("::").next());
                    let names: Vec<&str> = names.chain(written).collect();
                    // `impl IntoIterator for &List`
                    let mut inside = tree.inside(*target);
                    let ty = inside.find(|&id| matches!(tree.kind(id), Kind::NamedType { .. }));
                    let types = file.names.globals(ty.unwrap_or(*target)).iter();
                    let is_any = tree.text(tree.node(*target).span).contains('$');
                    // In a `macro_rules`, the trait can be an input.
                    let written = tree.text(tree.node(interface).span);
                    let can_be_any = written.contains('$');
                    if names.contains(&"PartialEq") || can_be_any {
                        // `impl PartialEq<Name> for str` is about the `Name`.
                        let others = tree.inside(interface).skip(1);
                        let others = others.flat_map(|id| file.names.globals(id));
                        let types: Vec<&String> = types.clone().chain(others).collect();
                        found.compares_any |= is_any;
                        found.compares_unknown |= types.is_empty() || can_be_any;
                        found.comparing.extend(types.into_iter().cloned());
                    }
                    if can_be_any || names.iter().any(|name| CHANGING.contains(name)) {
                        found.changing.extend(types.cloned());
                        found.changes_any |= is_any;
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// The parts of one case of an enum, which has the names `types`.
    fn add_case(&mut self, tree: &Tree, types: &[String], case: NodeId) {
        let Kind::Variant { name, parts, .. } = tree.kind(case) else {
            return;
        };
        /// No real name of a case is longer, and each one has the name of the enum in it.
        const MAX_LENGTH: usize = 1_000;

        // Most cases have nothing in them.
        if parts.is_empty() {
            return;
        }
        let mut names = names_of(tree, parts);
        if names.is_empty() {
            names.extend((0..parts.len()).map(|number| number.to_string()));
        }
        self.used.extend(names.iter().cloned());
        let name = tree.text(*name);
        for ty in types.iter().filter(|ty| ty.len() + name.len() < MAX_LENGTH) {
            let case = format!("{ty}::{name}");
            self.types.push((case.clone(), names.clone()));
            self.cases.push(case);
        }
    }
}

/// All words in calls of the project's own macros, such as `Name` in `wrapper!(Name)`.
fn given_to_macros(project: &Project) -> HashSet<String> {
    let files: Vec<_> = project.files().collect();
    let words = files.par_iter().flat_map_iter(|(_, file)| {
        let tree = &file.tree;
        let calls = tree.nodes().filter(|&node| {
            let Kind::Macro { path, .. } = tree.kind(node) else {
                return false;
            };
            let name = tree.kind(*path).name().map(|name| tree.text(name));
            name.is_some_and(|name| !project.macros(name).is_empty())
        });
        let words = calls.flat_map(|node| tree.tokens(tree.node(node).span));
        words.map(|&word| tree.text(word).to_owned())
    });
    words.collect()
}

/// The names of fields, where they are defined, filled or matched.
fn names_of(tree: &Tree, fields: &[NodeId]) -> Vec<String> {
    let names = fields.iter().filter_map(|&node| match *tree.kind(node) {
        Kind::Named { name, .. }
        | Kind::FieldDef {
            name: Some(name), ..
        } => Some(tree.text(name).to_owned()),
        _ => None,
    });
    names.collect()
}

/// Whether a `#[derive(..)]` of a type has one of these names.
fn derives(tree: &Tree, ty: NodeId, is_wanted: impl Fn(&str) -> bool) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    tree.extra(ty).iter().any(|&id| {
        let is_attribute = matches!(tree.kind(id), Kind::Attribute { .. });
        let text = tree.text(tree.node(id).span);
        // It can also be in a `cfg_attr`.
        let derived = text.split_once("derive").filter(|_| is_attribute);
        derived.is_some_and(|(_, names)| names.split(|c| !is_word(c)).any(&is_wanted))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(code: &str) -> Fields {
        let tree = zeroday_rust::read(code.to_owned());
        let project = Project::new(vec![("src/lib.rs".to_owned(), tree)], Vec::new());
        Fields::of(&project)
    }

    #[test]
    fn a_path_has_an_end() {
        let fields = fields("struct A { a: B, b: B, c: B, d: B }");
        let path = |names: &[&str]| {
            let parts = names.iter().map(|name| fields.part(name));
            parts.fold(Path::WHOLE, Path::then)
        };
        assert_eq!(path(&["a", "b", "c"]).parts().len(), 3);
        let long = path(&["a", "b", "c", "d"]);
        assert!(long.is_vague() && long.parts() == path(&["a", "b", "c"]).parts());
        assert_eq!(long.first(1), path(&["a"]).then(Path::VAGUE));
        assert!(fields.is_in(long, path(&["a", "b"]).then(Path::VAGUE)));
        assert!(!fields.is_in(path(&["a", "b"]), path(&["a"])));
    }

    #[test]
    fn fields_of_one_type_are_apart() {
        let fields = fields(
            "struct User { name: A, id: B, team: Team } struct Team { name: A, size: C }
             fn f() { x.other; }",
        );
        let meet = |a: &str, b: &str| fields.meet(fields.part(a), fields.part(b));
        let unknown = Meeting::Together(Path::VAGUE, Path::VAGUE);
        assert_eq!(meet("id", "team"), Meeting::Apart);
        // Not every type with a `name` has an `id`, so it needs the type.
        assert!(fields.is_unsure("name") && !fields.is_unsure("id"));
        assert_eq!(meet("name", "id"), unknown);
        let user = fields.types.keys().find(|name| name.ends_with("User"));
        let user = fields.part_of(user.into_iter(), "name");
        assert_eq!(fields.meet(user, fields.part("id")), Meeting::Apart);
        assert_eq!(fields.meet(user, fields.part("size")), unknown);
        // Nobody defines this one.
        assert_eq!(meet("id", "other"), unknown);
        assert_eq!(
            meet("id", "id"),
            Meeting::Together(Path::WHOLE, Path::WHOLE)
        );
    }

    #[test]
    fn a_part_is_in_the_whole() {
        let fields = fields("struct User { name: A, id: B }");
        let name = fields.part("name");
        let meet = |held, read| fields.meet(held, read);
        assert_eq!(
            meet(Path::WHOLE, name),
            Meeting::Together(Path::WHOLE, name)
        );
        assert_eq!(
            meet(name, Path::WHOLE),
            Meeting::Together(name, Path::WHOLE)
        );
        let unknown = Meeting::Together(Path::VAGUE, Path::VAGUE);
        assert_eq!(meet(name, Path::VAGUE), unknown);
    }

    #[test]
    fn places_in_a_tuple_are_apart() {
        let fields = fields("");
        let [first, second] = [0, 1].map(|number| fields.in_tuple(number, 2));
        assert_eq!(fields.meet(first, second), Meeting::Apart);
        // After `(a, b) = pair` we do not know how many there are.
        assert_eq!(fields.meet(first, fields.part("1")), Meeting::Apart);
        assert!(fields.in_tuple(20, 30).is_vague());
    }
}
