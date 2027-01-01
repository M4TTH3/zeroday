//! Which part of a value something is about, such as the `name` in `user.name`.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{File, Kind, NodeId, Place, Project, Tree, is_text_or_list};

use crate::{functions, library, shared};

/// How many names a path can have. After that, it is about everything below.
const MAX_PARTS: usize = 3;

/// The longest tuple that is taken apart.
const MAX_TUPLE: usize = 16;

/// One step into a value, such as `.name` or `.0`. The number of a [`Known`] part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Part(u32);

impl Part {
    /// See [`Path::ERROR`].
    const ERROR: Part = Part(1);
}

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
    /// What it leaves out. That is [`FUNCTIONS`], [`ERROR`] or both. A path must stay small, as
    /// there are millions of them.
    without: u8,
}

/// The functions in there, as nobody calls them.
const FUNCTIONS: u8 = 1;
/// The error of the value at the end of the path, but not those of what is in there.
const ERROR: u8 = 2;

impl Path {
    /// Everything that is further inside is not told apart.
    pub const MAX_PARTS: usize = MAX_PARTS;

    /// The value itself.
    pub const WHOLE: Path = Path {
        parts: [Part(0); MAX_PARTS],
        len: 0,
        is_vague: false,
        is_answer: false,
        without: 0,
    };

    /// Comes after all others when they are sorted.
    pub const LAST: Path = Path {
        parts: [Part(u32::MAX); MAX_PARTS],
        len: u8::MAX,
        is_vague: true,
        is_answer: true,
        without: u8::MAX,
    };

    /// Something in a value.
    pub const VAGUE: Path = Path {
        is_vague: true,
        ..Path::WHOLE
    };

    /// Something in a value, but not in the functions that it holds.
    pub const UNCALLED: Path = Path {
        without: FUNCTIONS,
        ..Path::VAGUE
    };

    /// What is in the `Err` of a `Result`. All other paths are about what is in the `Ok`, so
    /// `Ok(name)` is like the `name` itself.
    pub const ERROR: Path = Path {
        parts: [Part::ERROR, Part(0), Part(0)],
        len: 1,
        ..Path::WHOLE
    };

    /// All of a value but its error, for somebody who only gets what is in the `Ok`.
    pub const FINE: Path = Path {
        without: ERROR,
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

    /// Whether it is about the error of the value, or a part of that.
    pub fn is_error(&self) -> bool {
        self.parts().first() == Some(&Part::ERROR)
    }

    fn leaves_out(&self, what: u8) -> bool {
        self.without & what != 0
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
            without: self.without & FUNCTIONS,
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
        if !next.parts().is_empty() {
            self.without &= FUNCTIONS;
        }
        for &part in next.parts() {
            if self.is_vague {
                self.without |= next.without & FUNCTIONS;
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
        self.without |= next.without;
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
        rest.without = self.without;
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

/// Whether some names are all for a struct or a case, so that `Row(a)` makes a value. An imported C
/// function can look the same, as in `RegCloseKey(key)`.
pub fn makes_a_value(project: &Project, names: &[String]) -> bool {
    let is_case = |place: &Place| {
        let tree = &project.file(place.file).tree;
        matches!(
            tree.kind(place.node),
            Kind::TypeDef { .. } | Kind::Variant { .. }
        )
    };
    let places = |name: &String| project.defined(name).iter().chain(project.cases(name));
    let mut places = names.iter().flat_map(places);
    places.next().is_some_and(is_case) && places.all(is_case)
}

/// The names of all fields in the project.
#[derive(Default)]
pub struct Fields {
    names: HashMap<String, u32>,
    parts: Vec<Known>,
    siblings: Vec<HashSet<u32>>,
    /// The part for a name if we do not know the type, by the number of the name.
    plain: Vec<Part>,
    /// The parts that only hold functions.
    functions: HashSet<Part>,
    /// The parts that only one value has, such as a `String`. A clone has its own one.
    unshared: HashSet<Part>,
    /// The structs that only hold functions, by their full names.
    of_functions: HashSet<String>,
    /// The names that only some types have next to each other.
    unsure: HashSet<u32>,
    /// The parts of your own structs, without those that can turn into something else. A
    /// value with one of them never has a part of another struct.
    fixed: HashSet<Part>,
    /// The full names of your own types that cannot turn into something else.
    fixed_types: HashSet<String>,
    /// The parts of each type, by its full name. That can also be a case of an enum.
    types: HashMap<String, HashMap<u32, Part>>,
    /// The full names of all cases of enums.
    cases: HashSet<String>,
    /// For tuples of each length, the parts.
    tuples: Vec<Vec<Part>>,
    /// The first name that is no number. All before it are from a tuple, or from an error.
    first_word: u32,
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

/// Traits that do the same with a method. Somebody can derive them with a library. The last two
/// give a type the methods of one of its fields.
const DERIVED: &[&str] = &[
    "AsMut",
    "AsRef",
    "Borrow",
    "BorrowMut",
    "Into",
    "Delegate",
    "Shrinkwrap",
];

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
        // Number 1 is for the error of a `Result`. No field can have this name.
        let error = fields.name("(error)");
        fields.plain.push(Part::ERROR);
        fields.new_part(error, 0);
        for length in 0..=MAX_TUPLE {
            let names = (0..length).map(|number| number.to_string());
            let names: BTreeSet<u32> = names.map(|name| fields.name(&name)).collect();
            // In the order of the numbers.
            let parts: BTreeMap<u32, Part> = fields.new_type(&names).into_iter().collect();
            fields.tuples.push(parts.into_values().collect());
        }
        fields.first_word = fields.names.len() as u32;
        let mut types: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for file in &found {
            fields.changing.extend(file.changing.iter().cloned());
            fields.comparing.extend(file.comparing.iter().cloned());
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
        let is_plain =
            |ty: &str| is_text_or_list(ty) || library::cannot_hold_text(project.libraries(), ty);
        fields.compares_others = found.iter().any(|file| {
            let mut types = file.comparing.iter();
            file.compares_unknown
                || types.any(|ty| {
                    !project.is_own(ty) && !library::cannot_hold_text(project.libraries(), ty)
                })
        });
        follow_aliases(project, &mut fields.changing);
        follow_aliases(project, &mut fields.comparing);
        fields.comparing.retain(|ty| !is_plain(ty));
        fields.add_structs(project, types, &found);
        fields.add_functions(project);
        fields.add_unshared(project);
        fields.add_cases(cases);
        fields
    }

    /// Adds the parts of each struct, and finds out which are fixed.
    fn add_structs(
        &mut self,
        project: &Project,
        types: Vec<(&str, BTreeSet<&str>)>,
        found: &[Found],
    ) {
        let unions = found.iter().flat_map(|file| &file.unions);
        let unions: HashSet<&str> = unions.map(String::as_str).collect();
        let given_away = found.iter().flat_map(|file| &file.given_away);
        let given_away: HashSet<&str> = given_away.map(String::as_str).collect();
        let turning = found.iter().flat_map(|file| &file.turning);
        let mut turning: HashSet<String> = turning.cloned().collect();
        follow_aliases(project, &mut turning);
        // Names in a type that is fixed, and in one that is not.
        let mut fixed: HashSet<u32> = HashSet::new();
        let mut loose: HashSet<u32> = HashSet::new();
        for (ty, names) in types {
            // `Data(state)` has a `0`, but a library reads the `state` without it.
            let is_number = |name: &&str| name.starts_with(|c: char| c.is_ascii_digit());
            let can_turn = unions.contains(ty)
                || turning.contains(ty)
                || given_away.contains(ty.rsplit("::").next().unwrap_or(ty))
                || self.changing.contains(ty)
                || !project.is_own(ty);
            let is_loose = can_turn || names.iter().any(is_number);
            if !can_turn {
                self.fixed_types.insert(ty.to_owned());
            }
            let names: BTreeSet<u32> = names.into_iter().map(|name| self.name(name)).collect();
            let parts = match unions.contains(ty) {
                // All fields are at the same place, so none is next to another.
                true => {
                    let alone = names.into_iter();
                    let alone = alone.map(|name| self.new_type(&BTreeSet::from([name])));
                    alone.flatten().collect()
                }
                false => self.new_type(&names),
            };
            if is_loose {
                loose.extend(parts.keys());
            } else {
                fixed.extend(parts.keys());
                self.fixed.extend(parts.values());
            }
            self.types.insert(ty.to_owned(), parts);
        }
        self.find_plain_ones();
        // Without the type, a name can be in any of them.
        for &name in fixed.difference(&loose) {
            self.fixed.insert(self.plain[name as usize]);
        }
    }

    /// Whether a function can take the arguments of a method call. It cannot if it wants
    /// one of your own types, and gets another one.
    pub fn fits(&self, project: &Project, call: Place, function: Place) -> bool {
        let file = project.file(call.file);
        let tree = &project.file(function.file).tree;
        let (Kind::MethodCall { args, .. }, Kind::Function { params, .. }) =
            (file.tree.kind(call.node), tree.kind(function.node))
        else {
            return true;
        };
        let inputs = params
            .iter()
            .skip(usize::from(tree.is_method(function.node)));
        // With a `#[cfg]`, nobody knows which is which.
        let is_plain = |&id: &NodeId| !tree.is_conditional(id);
        if args.len() != inputs.len() || !params.iter().all(is_plain) {
            return true;
        }
        let known = |place: Place| {
            let ty = project.type_of(place)?;
            let name = ty.with_target().last()?.name.clone();
            let is_one = |at: &Place| {
                let kind = project.file(at.file).tree.kind(at.node);
                matches!(kind, Kind::TypeDef { .. })
            };
            let defined = project.defined(&name);
            let is_it = self.fixed_types.contains(&name) && defined.iter().all(is_one);
            is_it.then_some((name, defined))
        };
        args.iter().zip(inputs).all(|(&arg, &input)| {
            let wanted = known(Place {
                node: input,
                ..function
            });
            let given =
                wanted.and_then(|wanted| Some((wanted, known(Place { node: arg, ..call })?)));
            given.is_none_or(|((wanted, places), (given, others))| {
                let last = |name: &str| name.rsplit("::").next().map(str::to_owned);
                last(&wanted) == last(&given) || places.iter().any(|at| others.contains(at))
            })
        })
    }

    /// Whether a clone has its own one of this part. For `row.id` with a `row: Arc<Mutex<Row>>`,
    /// it is the first field that says so.
    pub fn is_unshared(&self, at: Path) -> bool {
        let first = at.parts().first();
        first.is_some_and(|part| self.unshared.contains(part))
    }

    /// Finds the fields that only one value has. For a value of an unknown type, all fields with
    /// that name have to be like that.
    fn add_unshared(&mut self, project: &Project) {
        let files: Vec<_> = project.files().collect();
        let found = files.par_iter().flat_map_iter(|&(id, file)| {
            let fields = file.tree.nodes().filter_map(|node| {
                let Kind::FieldDef { name, .. } = *file.tree.kind(node) else {
                    return None;
                };
                let name = *self.names.get(file.tree.text(name?))?;
                Some((
                    file,
                    node,
                    name,
                    shared::is_unshared(project, Place { file: id, node }),
                ))
            });
            fields.collect::<Vec<_>>()
        });
        let found: Vec<_> = found.collect();
        let mut all: HashMap<u32, bool> = HashMap::new();
        for &(file, field, name, is_one) in &found {
            *all.entry(name).or_insert(true) &= is_one;
            let parent = file.tree.node(field).parent.filter(|_| is_one);
            let owner = parent.map(|owner| file.names.globals(file.tree.name_node(owner)));
            let parts = owner.into_iter().flatten();
            let parts = parts.filter_map(|ty| self.types.get(ty)?.get(&name));
            self.unshared.extend(parts);
        }
        let all = all.into_iter().filter(|&(_, is_one)| is_one);
        let all = all.map(|(name, _)| self.plain[name as usize]);
        self.unshared.extend(all);
    }

    /// Finds the fields and structs that only hold functions. For a value of an unknown type,
    /// all fields with that name have to be like that.
    fn add_functions(&mut self, project: &Project) {
        let files: Vec<_> = project.files().collect();
        let found = files.par_iter().flat_map_iter(|&(id, file)| {
            let tree = &file.tree;
            tree.nodes().filter_map(move |node| match *tree.kind(node) {
                Kind::FieldDef { name, ty } => {
                    let ty = Place { file: id, node: ty };
                    let owner = tree.name_node(tree.node(node).parent?);
                    let is_one = functions::is_all_that_is_in(project, ty);
                    let name = name.map(|name| tree.text(name));
                    Some((name, is_one, file.names.globals(owner)))
                }
                _ => None,
            })
        });
        let found: Vec<_> = found.collect();
        // Whether some fields with a name are like that, and whether all are.
        let mut plain: HashMap<u32, (bool, bool)> = HashMap::new();
        let mut types: HashMap<&String, bool> = HashMap::new();
        for (name, is_one, owners) in found {
            for owner in owners {
                *types.entry(owner).or_insert(true) &= is_one;
            }
            let Some(&name) = name.and_then(|name| self.names.get(name)) else {
                continue;
            };
            let (some, all) = plain.entry(name).or_insert((false, true));
            *some |= is_one;
            *all &= is_one;
            if is_one {
                let parts = owners
                    .iter()
                    .filter_map(|ty| self.types.get(ty)?.get(&name));
                self.functions.extend(parts);
            }
        }
        for (name, (some, all)) in plain {
            if all {
                self.functions.insert(self.plain[name as usize]);
            } else if some {
                self.unsure.insert(name);
            }
        }
        let types = types.into_iter().filter(|&(_, is_one)| is_one);
        self.of_functions = types.map(|(ty, _)| ty.clone()).collect();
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

    /// The place of an argument of `Row(a, b)`, for all names of the `Row`. See [`makes_a_value`].
    pub fn place_in_new(&self, names: &[String], number: usize, count: usize) -> Path {
        match names.iter().any(|name| self.is_case(name)) {
            true => self.part_of(names.iter(), &number.to_string()),
            false => self.in_tuple(number, count),
        }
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

    /// The names of all fields, by their number.
    pub fn names_by_number(&self) -> Vec<&str> {
        let mut names = vec![""; self.names.len()];
        for (name, &number) in &self.names {
            names[number as usize] = name;
        }
        names
    }

    /// A path as text, such as `.user.name`, with how many names each part has next to it.
    /// `names` is from [`Fields::names_by_number`].
    pub fn text(&self, path: Path, names: &[&str]) -> String {
        let mut text = String::new();
        for part in path.parts() {
            let Known { name, siblings } = self.parts[part.0 as usize];
            let siblings = self.siblings.get(siblings as usize).map_or(0, HashSet::len);
            text += &format!(".{}/{siblings}", names[name as usize]);
        }
        for (is_so, what) in [(path.is_vague, " vague"), (path.is_answer, " answer")] {
            text += if is_so { what } else { "" };
        }
        if path.without != 0 {
            text += &format!(" without {}", path.without);
        }
        text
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

    /// The part with a name in one of your own structs. `None` for one that can turn into
    /// something else.
    pub fn fixed_part(&self, ty: &str, name: &str) -> Option<Path> {
        let part = self.types.get(ty)?.get(self.names.get(name)?)?;
        self.fixed.contains(part).then(|| Path::of(*part))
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

    /// The names of fields in some code.
    pub fn names_in(&self, file: &File, code: NodeId) -> HashSet<u32> {
        let tree = &file.tree;
        let words = tree.tokens(tree.node(code).span).iter();
        let names = words.filter_map(|&word| self.names.get(tree.text(word)));
        names.copied().collect()
    }

    /// The start of a path with the fields that have one of these names, and `more` after them. If
    /// there is none, it only has the first field.
    pub fn up_to_others(&self, path: Path, names: &HashSet<u32>, more: usize) -> Path {
        // A `pair.0` can also be a pattern or an item of a map.
        let name = |part: &Part| self.parts[part.0 as usize].name;
        let is_number = |part: &Part| name(part) < self.first_word;
        let is_it = |part: &&Part| is_number(part) || names.contains(&name(part));
        let parts = path.parts();
        let start = parts.iter().take_while(|part| is_number(part)).count();
        let count = parts.iter().take_while(is_it).count();
        let count = if count == start {
            start + 1
        } else {
            count + more
        };
        match count < parts.len() {
            true => path.first(count).all_of_it(),
            false => path,
        }
    }

    pub fn has_changing_types(&self) -> bool {
        !self.changing.is_empty()
    }

    /// Whether a type turns into something else, as in `(*guard).name`.
    pub fn is_changing(&self, ty: &str) -> bool {
        self.changing.contains(ty)
    }

    /// Whether nothing but functions is in a struct, by its full name.
    pub fn only_holds_functions(&self, ty: &str) -> bool {
        self.of_functions.contains(ty)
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
            && (inner.leaves_out(FUNCTIONS) || !outer.leaves_out(FUNCTIONS))
            && match inner.parts().get(length) {
                _ if !outer.leaves_out(ERROR) => true,
                Some(next) => *next != Part::ERROR,
                None => inner.leaves_out(ERROR),
            }
            && match outer.is_vague {
                true => length <= longer,
                false => length == longer && !inner.is_vague,
            }
    }

    /// Compares the part `held` with the part `read` of the same value.
    pub fn meet(&self, held: Path, read: Path) -> Meeting {
        if read.leaves_out(FUNCTIONS)
            && held
                .parts()
                .iter()
                .any(|part| self.functions.contains(part))
        {
            return Meeting::Apart;
        }
        for (&one, &two) in held.parts().iter().zip(read.parts()) {
            // Nothing else is next to an error. A `Result` has no fields.
            if one != two && [one, two].contains(&Part::ERROR) {
                return Meeting::Apart;
            }
            let are_fixed = self.fixed.contains(&one) && self.fixed.contains(&two);
            let (one, two) = (&self.parts[one.0 as usize], &self.parts[two.0 as usize]);
            if one.name == two.name && one.name != 0 {
                continue;
            }
            // `guard.name` can also be the `name` of what is in the `guard`. So it is only
            // another part if the type that has the first one has it too, or if none of those
            // types can be a guard.
            let has_both = self.siblings[one.siblings as usize].contains(&two.name);
            return match are_fixed || has_both {
                true => Meeting::Apart,
                false => Meeting::Together(Path::VAGUE, Path::VAGUE),
            };
        }
        let shared = held.parts().len().min(read.parts().len());
        let [next, wanted] = [held, read].map(|path| path.parts().get(shared).copied());
        let is_error = next == Some(Part::ERROR);
        if is_error && read.leaves_out(ERROR)
            || wanted == Some(Part::ERROR) && held.leaves_out(ERROR)
        {
            return Meeting::Apart;
        }
        let mut rest = match read.is_vague {
            // What is made of a `Result` is mostly one too, as in `timeout(time, load())`.
            true if is_error => Path::ERROR.then(Path::VAGUE),
            true => Path::VAGUE,
            false => held.after(shared),
        };
        let mut beyond = read.after(shared);
        // Who goes on into the data has already left the error behind.
        if next.is_none() && (wanted.is_some() || read.leaves_out(ERROR)) {
            rest.without &= FUNCTIONS;
        }
        if next.is_some() || wanted.is_none() && held.leaves_out(ERROR) {
            beyond.without &= FUNCTIONS;
        }
        Meeting::Together(rest, beyond)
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
    /// Types with an `impl` that gives a part of them as another type.
    turning: Vec<String>,
    /// Words in macro calls between other items, such as `Guard` in `forward!(Guard, inner)`.
    /// Those can write any `impl`.
    given_away: Vec<String>,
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
                    let changes = |name: &str| CHANGING.contains(&name) || DERIVED.contains(&name);
                    if tree.derives(node, changes) {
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
                Kind::Macro { .. } if is_an_item(tree, node) => {
                    let words = tree.tokens(tree.node(node).span).iter();
                    let words = words.map(|&word| tree.text(word));
                    let names = words.filter(|word| word.starts_with(char::is_uppercase));
                    found.given_away.extend(names.map(str::to_owned));
                }
                Kind::Impl {
                    interface,
                    target,
                    items,
                } => {
                    // `delegate! { to self.inner { fn save(&self); } }`
                    if items
                        .iter()
                        .any(|&item| matches!(tree.kind(item), Kind::Macro { .. }))
                    {
                        let types = file.names.globals(tree.name_node(*target)).iter();
                        found.turning.extend(types.cloned());
                    }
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
                    if names.iter().any(|name| DERIVED.contains(name)) {
                        found.turning.extend(types.clone().cloned());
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

/// Whether something is next to functions and types, and not in the code of one.
fn is_an_item(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent.map(|parent| tree.kind(parent));
    matches!(parent, None | Some(Kind::File { .. } | Kind::Module { .. }))
}

/// After `type A = B`, an `impl` for `A` is one for `B`.
fn follow_aliases(project: &Project, types: &mut HashSet<String>) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(code: &str) -> Fields {
        let tree = zeroday_rust::read(code.to_owned());
        let project = Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            Vec::new(),
            zeroday_libraries::known(),
        );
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
    fn a_path_can_be_shown() {
        let fields = fields("struct A { a: B, b: B }");
        let names = fields.names_by_number();
        let show = |path: Path| fields.text(path, &names);
        let path = fields.part("a").then(fields.part("b"));
        assert_eq!(show(path), ".a/2.b/2");
        assert_eq!(show(path.then(Path::VAGUE)), ".a/2.b/2 vague");
        assert_eq!(show(Path::WHOLE), "");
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
        // Not every type with a `name` has an `id`, but no type turns into another one.
        assert!(fields.is_unsure("name") && !fields.is_unsure("id"));
        assert_eq!(meet("name", "id"), Meeting::Apart);
        let user = fields.types.keys().find(|name| name.ends_with("User"));
        let user = fields.part_of(user.into_iter(), "name");
        assert_eq!(fields.meet(user, fields.part("id")), Meeting::Apart);
        assert_eq!(fields.meet(user, fields.part("size")), Meeting::Apart);
        // Nobody defines this one.
        assert_eq!(meet("id", "other"), unknown);
        assert_eq!(
            meet("id", "id"),
            Meeting::Together(Path::WHOLE, Path::WHOLE)
        );
    }

    /// A `Guard` can be a `User` too if something turns it into one.
    #[test]
    fn a_value_is_only_one_type() {
        let types = "struct Guard { inner: User } struct User { size: B }";
        let is_apart = |more: &str| {
            let fields = fields(&format!("{types} {more}"));
            fields.meet(fields.part("inner"), fields.part("size")) == Meeting::Apart
        };
        assert!(is_apart("impl Guard { fn new() {} }"));
        assert!(is_apart("impl Clone for Guard {}"));
        assert!(!is_apart("impl std::ops::Deref for Guard {}"));
        assert!(!is_apart("impl AsRef<User> for Guard {}"));
        assert!(!is_apart("type Lock = Guard; impl AsRef<User> for Lock {}"));
        assert!(!is_apart(
            "impl Guard { delegate! { to self.inner { fn save(&self); } } }"
        ));
        assert!(!is_apart("forward!(Guard, inner);"));
        assert!(!is_apart(
            "#[derive(Shrinkwrap)] struct Other { inner: User }"
        ));
        assert!(!is_apart("union Both { size: B, id: B }"));
        // The type of a value says more than the names of its fields.
        let fields = fields(&format!(
            "{types} struct Other {{ size: C, id: C }} impl Deref for Other {{}}"
        ));
        let user = fields.types.keys().find(|name| name.ends_with("User"));
        let size = fields.part_of(user.into_iter(), "size");
        let meet = |size| fields.meet(fields.part("inner"), size);
        assert_eq!(meet(size), Meeting::Apart);
        assert_ne!(meet(fields.part("size")), Meeting::Apart);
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

    /// Who only gets what is in a value cannot get what comes out of a function in there.
    #[test]
    fn functions_that_nobody_calls() {
        let fields = fields(
            "struct Hooks { runs: Vec<Box<dyn Fn(&str)>>, all: Vec<fn(u8)>, name: String }
             struct Names { all: Vec<String> }",
        );
        let get = |held: Path| fields.meet(held, Path::UNCALLED);
        assert_eq!(get(fields.part("runs")), Meeting::Apart);
        assert_ne!(get(fields.part("name")), Meeting::Apart);
        // This name can also be the one of a list of texts.
        assert_ne!(get(fields.part("all")), Meeting::Apart);
        let of = |ty: &str, name: &str| {
            let ty = fields.types.keys().find(|full| full.ends_with(ty));
            fields.part_of(ty.into_iter(), name)
        };
        assert_eq!(get(of("Hooks", "all")), Meeting::Apart);
        assert_ne!(get(of("Names", "all")), Meeting::Apart);
        assert!(fields.is_in(Path::UNCALLED, Path::VAGUE));
        assert!(!fields.is_in(Path::VAGUE, Path::UNCALLED));
    }

    /// Only what is made with `Err(..)` is in the error, and that is next to everything else.
    #[test]
    fn an_error_is_apart() {
        let fields = fields("struct User { name: A, id: B }");
        let name = fields.part("name");
        let meet = |held, read| fields.meet(held, read);
        let whole = Path::WHOLE;
        assert_eq!(meet(Path::ERROR, Path::FINE), Meeting::Apart);
        assert_eq!(meet(Path::ERROR, name), Meeting::Apart);
        assert_eq!(meet(name, Path::ERROR), Meeting::Apart);
        assert_eq!(meet(Path::ERROR, Path::FINE.then(name)), Meeting::Apart);
        let error = Meeting::Together(Path::ERROR, whole);
        assert_eq!(meet(Path::ERROR, whole), error);
        assert_eq!(
            meet(whole, Path::FINE),
            Meeting::Together(whole, Path::FINE)
        );
        assert_eq!(
            meet(Path::FINE, whole),
            Meeting::Together(Path::FINE, whole)
        );
        assert_eq!(meet(Path::FINE, name), Meeting::Together(whole, name));
        assert_eq!(meet(Path::FINE, Path::ERROR), Meeting::Apart);
        assert_eq!(meet(name, Path::FINE), Meeting::Together(name, whole));
        // The `name` can have an error too, which is another one.
        let inside = name.then(Path::ERROR);
        assert_eq!(meet(inside, Path::FINE), Meeting::Together(inside, whole));
        assert_eq!(meet(inside, name.then(Path::FINE)), Meeting::Apart);
        // It stays one if nobody knows what is done with it.
        let vague = Path::ERROR.then(Path::VAGUE);
        let unknown = Meeting::Together(vague, Path::VAGUE);
        assert_eq!(meet(Path::ERROR.then(name), Path::VAGUE), unknown);
        let is_in = |inner, outer| fields.is_in(inner, outer);
        let fine = Path::FINE.then(Path::VAGUE);
        assert!(is_in(Path::FINE, Path::VAGUE) && is_in(name, fine));
        assert!(!is_in(whole, fine) && !is_in(Path::ERROR, fine));
        assert_eq!(std::mem::size_of::<Path>(), 16);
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
