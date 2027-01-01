//! Data that one function puts into a field and another one reads, if nobody has to call both.
//!
//! In a library, `Header::read` puts a number of a file into `self.end`, and `Header::size` reads
//! it. Only the users of the library call the two. With [`Taint::through_fields`], everything
//! that gets a `Header` gets what any function puts into one. That is also so for a `Vec<Header>`
//! and for a `File` with a `Header` in it.
//!
//! [`Taint::through_fields`]: crate::Taint::through_fields

use std::collections::{BTreeMap, HashMap, VecDeque};

use zeroday_ast::{Guess, Kind, NodeId, Place, Project, TUPLE, Tree, Type, TypeFact};

use crate::fields::{Fields, Path};
use crate::follow::Summary;
use crate::library;
use crate::marks::{Label, MAX_MARKS, Mark};
use crate::route::Trail;

/// What is in the fields of the project's own types, by their full names. Each field with data has
/// the shortest way to it.
#[derive(Default)]
pub struct Filled(HashMap<String, BTreeMap<Path, Trail>>);

impl Filled {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds what a function puts into the fields of its result and of its inputs, and what is in
    /// the values that it gives away. `known` is what was in its inputs.
    pub fn add(
        &mut self,
        project: &Project,
        fields: &Fields,
        function: Place,
        summary: &Summary,
        known: &Filled,
    ) {
        let mut found = Filled::default();
        let mut is_cut = false;
        let tree = &project.file(function.file).tree;
        let types_of = |node: NodeId| types_at(project, fields, Place { node, ..function });
        if let Kind::Function { params, result, .. } = tree.kind(function.node) {
            let given = result.map(|node| written(project, Place { node, ..function }));
            let given = given.iter().flatten();
            // Your own function makes it, so that is also for the `App` in a `Json<App>`.
            let types = given.flat_map(|ty| types_in(project, fields, ty, |_| false));
            let types: Vec<_> = types.collect();
            for (_, mark, trail) in summary.result.iter() {
                found.put_all(&types, mark, trail, fields);
            }
            let types: Vec<_> = params.iter().map(|&param| types_of(param)).collect();
            is_cut = types.iter().any(|types| known.count(types) > MAX_MARKS);
            for (input, mark, trail) in summary.changes.iter() {
                let types = types.get(input).map_or(&[][..], Vec::as_slice);
                found.put_all(types, mark, trail, fields);
            }
        }
        for (ty, given) in &summary.given_away {
            for (_, mark, trail) in given.iter() {
                found.put(ty, mark, trail);
            }
        }
        for (ty, ways) in found.0 {
            for (path, trail) in ways {
                // See `told_apart`. We know better where in this field the data is.
                let is_old = is_cut && known.has_it_in(&ty, path, &trail);
                if !is_old {
                    self.put(&ty, field_with_data(path), &trail);
                }
            }
        }
    }

    /// How many fields with data somebody gets with these types.
    fn count(&self, types: &[(Path, String)]) -> usize {
        let counts = types.iter().filter_map(|(_, ty)| self.0.get(ty));
        counts.map(BTreeMap::len).sum()
    }

    /// Whether data that comes out of a field is in one of the fields of this one.
    fn has_it_in(&self, ty: &str, field: Path, trail: &Trail) -> bool {
        let Some(way) = trail.before_field() else {
            return false;
        };
        let ways = self.0.get(ty).into_iter();
        let mut inside = ways
            .flat_map(|ways| ways.range(field..))
            .take_while(|(path, _)| path.parts().starts_with(field.parts()));
        let is_deeper = |path: &Path| path.parts().len() > field.parts().len();
        inside.any(|(path, known)| is_deeper(path) && known.id() == way.id())
    }

    /// Adds what a mark of a value says about the own types in there.
    fn put_all(&mut self, types: &[(Path, String)], mark: Mark, trail: &Trail, fields: &Fields) {
        for (at, ty) in types {
            if let Some(mark) = mark.read(*at, fields) {
                self.put(ty, mark, trail);
            }
        }
    }

    /// Says whether that is a new field, or a shorter way to a known one.
    fn put(&mut self, ty: &str, mark: Mark, trail: &Trail) -> bool {
        // If we do not know which field it is, that would be too much. An error is a part of a
        // `Result`, and not of what is in the `Ok`.
        let at = mark.at;
        let is_field = !at.parts().is_empty() && !at.is_answer() && !at.is_error();
        // Otherwise a client leads to its answers, to the token in one of them, and from there to
        // everything that has a token.
        let is_field = is_field && !trail.is_vague();
        if !is_field || !matches!(mark.label, Label::Source(_)) {
            return false;
        }
        if !self.0.contains_key(ty) {
            self.0.insert(ty.to_owned(), BTreeMap::new());
        }
        let known = self.0.get(ty).and_then(|ways| ways.get(&at));
        let is_new = known.is_none_or(|known| trail.len() < known.len());
        if is_new && let Some(ways) = self.0.get_mut(ty) {
            ways.insert(at, trail.clone());
        }
        is_new
    }

    /// Adds what is in the fields of a type that is in another one. If `Header` has data in its
    /// `end`, a `File` has it in `header.end`, and the other way round.
    pub fn spread(&mut self, all: &[Holder], fields: &Fields) {
        let mut around: HashMap<&str, Vec<&Holder>> = HashMap::new();
        for holder in all {
            around.entry(&holder.outer).or_default().push(holder);
            if holder.inner != holder.outer {
                around.entry(&holder.inner).or_default().push(holder);
            }
        }
        // Types can hold each other, and then there are very many ways. So each one goes on by
        // itself, and only once.
        let ways = self
            .0
            .iter()
            .flat_map(|(ty, ways)| ways.keys().map(move |path| (ty, *path)));
        let mut todo: Vec<(String, Path)> = ways.map(|(ty, path)| (ty.clone(), path)).collect();
        todo.sort();
        let mut todo = VecDeque::from(todo);
        while let Some((ty, path)) = todo.pop_front() {
            let Some(trail) = self.0.get(&ty).and_then(|ways| ways.get(&path)).cloned() else {
                continue;
            };
            for Holder { outer, at, inner } in around.get(&*ty).into_iter().flatten() {
                if *outer == ty
                    && let Some(mark) = field_with_data(path).read(*at, fields)
                    && self.put(inner, mark, &trail)
                {
                    todo.push_back((inner.clone(), mark.at));
                }
                let path = at.then(path);
                if *inner == ty
                    && !path.is_vague()
                    && self.put(outer, field_with_data(path), &trail)
                {
                    todo.push_back((outer.clone(), path));
                }
            }
        }
    }

    /// Adds the fields that are not known yet. Says whether there are any.
    pub fn add_new(&mut self, other: Filled) -> bool {
        let mut is_new = false;
        for (name, ways) in other.0 {
            let known = self.0.entry(name).or_default();
            for (path, trail) in ways {
                known.entry(path).or_insert_with(|| {
                    is_new = true;
                    trail
                });
            }
        }
        is_new
    }

    /// What is in the fields of an input, or of what has a type in the code. `None` if there is
    /// nothing.
    pub fn of_input(
        &self,
        project: &Project,
        fields: &Fields,
        param: Place,
    ) -> Option<Vec<(Path, Trail)>> {
        if self.is_empty() {
            return None;
        }
        let mut found = Vec::new();
        for (at, ty) in types_at(project, fields, param) {
            let ways = self.0.get(&ty).into_iter().flatten();
            let ways = ways.map(|(path, trail)| (at.then(*path), trail.clone()));
            found.extend(ways.filter(|(path, _)| !path.is_vague()));
        }
        // With more, nobody tells them apart anyway.
        if found.len() > MAX_MARKS {
            found = told_apart(project, fields, param, found);
        }
        (!found.is_empty()).then_some(found)
    }

    /// Whether [`Filled::of_input`] has something.
    pub fn is_in(&self, project: &Project, fields: &Fields, param: Place) -> bool {
        let is_filled = |(_, ty): &(Path, String)| self.0.contains_key(ty);
        !self.is_empty() && types_at(project, fields, param).iter().any(is_filled)
    }
}

fn field_with_data(at: Path) -> Mark {
    Mark {
        at,
        ..Mark::default()
    }
}

/// Takes ways together if the function of an input does not tell them apart. If types hold each
/// other, as in a syntax tree, there are hundreds of ways to a field, but most functions only name
/// a few of them.
fn told_apart(
    project: &Project,
    fields: &Fields,
    param: Place,
    ways: Vec<(Path, Trail)>,
) -> Vec<(Path, Trail)> {
    /// How long a function can be that only gives a field. A long one that many others call would
    /// take time for each of them.
    const MAX_WORDS: usize = 50;

    let file = project.file(param.file);
    let mut around = file.tree.around(param.node);
    let function = around.find(|&id| matches!(file.tree.kind(id), Kind::Function { .. }));
    let Some(function) = function else {
        return ways;
    };
    let mut names = fields.names_in(file, function);
    // In `file.header().start`, only `header` names the field that it reads.
    let calls = project.calls();
    let called = calls.targets_of(
        Place {
            node: function,
            ..param
        },
        |_| Guess::Nothing,
    );
    for function in called.flat_map(|call| call.functions) {
        let file = project.file(function.file);
        if file.tree.tokens(file.tree.node(function.node).span).len() <= MAX_WORDS {
            names.extend(fields.names_in(file, function.node));
        }
    }
    let mut found: BTreeMap<Path, Trail> = BTreeMap::new();
    // It can still give a value to a function that asks for more fields.
    for more in (0..Path::MAX_PARTS).rev() {
        found.clear();
        for (path, trail) in &ways {
            let path = fields.up_to_others(*path, &names, more);
            let known = found.get(&path);
            if known.is_none_or(|known| trail.len() < known.len()) {
                found.insert(path, trail.clone());
            }
        }
        if found.len() <= MAX_MARKS {
            break;
        }
    }
    found.into_iter().collect()
}

/// A field of an own type that has another one in it, such as the `header` in
/// `struct File { header: Header }`, or the one of a `Part::First(header)`.
pub struct Holder {
    outer: String,
    at: Path,
    inner: String,
}

/// All fields of the project with an own type in them.
pub fn holders(project: &Project, fields: &Fields) -> Vec<Holder> {
    let mut found = Vec::new();
    for (file, code) in project.files() {
        let tree = &code.tree;
        for node in tree.nodes() {
            if !matches!(tree.kind(node), Kind::TypeDef { .. }) {
                continue;
            }
            for outer in code.names.globals(tree.name_node(node)) {
                for (at, node) in fields_of(tree, fields, outer, node) {
                    let types = types_at(project, fields, Place { file, node }).into_iter();
                    found.extend(types.map(|(way, inner)| Holder {
                        outer: outer.clone(),
                        at: at.then(way),
                        inner,
                    }));
                }
            }
        }
    }
    found
}

/// The fields in the definition of a type with this full name, and in the cases of an enum.
fn fields_of(tree: &Tree, fields: &Fields, ty: &str, definition: NodeId) -> Vec<(Path, NodeId)> {
    let Kind::TypeDef { parts, .. } = tree.kind(definition) else {
        return Vec::new();
    };
    let cases = parts.iter().filter_map(|&case| match tree.kind(case) {
        Kind::Variant { name, parts } => Some((format!("{ty}::{}", tree.text(*name)), parts)),
        _ => None,
    });
    let mut found = Vec::new();
    for (owner, all) in std::iter::once((ty.to_owned(), parts)).chain(cases) {
        let at = |name: &str| fields.part_of(std::iter::once(&owner), name);
        for (number, &part) in all.iter().enumerate() {
            let at = match tree.kind(part) {
                Kind::FieldDef { name, .. } => match name {
                    Some(name) => at(tree.text(*name)),
                    None if owner == ty => fields.in_tuple(number, all.len()),
                    None => at(&number.to_string()),
                },
                _ => continue,
            };
            found.push((at, part));
        }
    }
    found
}

/// The same as [`own_types`], for an input or for a field.
fn types_at(project: &Project, fields: &Fields, place: Place) -> Vec<(Path, String)> {
    if let Some(ty) = project.outer_type_of(place) {
        return own_types(project, fields, &ty);
    }
    let types = match *project.file(place.file).tree.kind(place.node) {
        Kind::FieldDef { ty, .. } | Kind::Param { ty: Some(ty), .. } => {
            written(project, Place { node: ty, ..place })
        }
        _ => Vec::new(),
    };
    let types = types.iter().flat_map(|ty| own_types(project, fields, ty));
    types.collect()
}

/// The type that somebody wrote. After `use lib::*`, nobody can tell what a `Lock<User>` is, but
/// it still has a `User`.
fn written(project: &Project, ty: Place) -> Vec<Type> {
    let tree = &project.file(ty.file).tree;
    let mut found = Vec::new();
    let mut todo = vec![ty.node];
    while let Some(node) = todo.pop() {
        if let Some(ty) = project.written_type(Place { node, ..ty }) {
            found.push(ty);
        } else if let Kind::NamedType { segments, types } = tree.kind(node) {
            let name: Vec<&str> = segments.iter().map(|&part| tree.text(part)).collect();
            if !library::only_names_a_type(project.libraries(), &name.join("::")) {
                todo.extend(types);
            }
        }
    }
    found
}

/// The full names of the project's own types that somebody gets with another type, and where they
/// are in it. That is an `App` for a `State<Arc<App>>`, with the same way to its fields, and so it
/// is for the pages of a `Vec<Page>`.
pub fn own_types(project: &Project, fields: &Fields, ty: &Type) -> Vec<(Path, String)> {
    types_in(project, fields, ty, |name| {
        library::hides_what_it_holds(project.libraries(), name)
    })
}

/// The same without the types in something that `hides` them. All others can hold a value, also
/// those that we do not know.
fn types_in(
    project: &Project,
    fields: &Fields,
    ty: &Type,
    hides: impl Fn(&Type) -> bool,
) -> Vec<(Path, String)> {
    let mut found = Vec::new();
    // What is closer comes first, because a `Tree<T>` can have more in it than we look at.
    let mut todo = VecDeque::from([(Path::WHOLE, ty.clone())]);
    while let Some((at, ty)) = todo.pop_front()
        && found.len() < MAX_TYPES
    {
        if at.is_vague() {
            // The tuple is too long to tell its parts apart, or this is too deep. Nobody uses
            // such a place, so we can stop here.
            continue;
        }
        let inside = if project.is_own(&ty.name) {
            let inside = own_parts(project, fields, &ty);
            found.push((at, ty.name));
            inside
        } else if hides(&ty) {
            continue;
        } else {
            parts(project, fields, ty)
        };
        todo.extend(inside.into_iter().map(|(place, ty)| (at.then(place), ty)));
    }
    found
}

/// Real types have one or two others in them.
const MAX_TYPES: usize = 20;

/// The types in one of a library, and where a value has them.
fn parts(project: &Project, fields: &Fields, ty: Type) -> Vec<(Path, Type)> {
    let places = if library::is_a_map(project.libraries(), &ty) && ty.args.len() == 1 {
        // The keys of a `StringHashMap<User>` are texts.
        vec![fields.in_tuple(1, 2)]
    } else if ty.name == TUPLE || library::is_a_map(project.libraries(), &ty) {
        // A map is the same as a list of pairs. It can also have a type for its hashes.
        let count = if ty.name == TUPLE { ty.args.len() } else { 2 };
        let places = (0..count).map(|number| fields.in_tuple(number, count));
        places.collect()
    } else if project.type_is(&ty.name, TypeFact::WithRest) {
        vec![fields.in_tuple(0, 2), fields.in_tuple(1, 2)]
    } else if library::can_have_an_error(&ty.name) {
        vec![Path::WHOLE, Path::ERROR]
    } else {
        vec![Path::WHOLE; ty.args.len()]
    };
    places.into_iter().zip(ty.args).collect()
}

/// The same for one of your own. A `Page<User>` has the `User` where its definition has a `T`, and
/// a `Reply<User>` can have it in a `Page<T>`. All other fields are the business of [`holders`].
fn own_parts(project: &Project, fields: &Fields, ty: &Type) -> Vec<(Path, Type)> {
    let mut found = Vec::new();
    if ty.args.is_empty() {
        return found;
    }
    for &definition in project.defined(&ty.name) {
        let tree = &project.file(definition.file).tree;
        for (at, field) in fields_of(tree, fields, &ty.name, definition.node) {
            let &Kind::FieldDef { ty: node, .. } = tree.kind(field) else {
                continue;
            };
            let node = Place { node, ..definition };
            let has_a_parameter = |ty: Type| ty.with_parts().any(|ty| ty.parameter().is_some());
            if project.written_type(node).is_some_and(has_a_parameter) {
                let ty = project.written_type_with(node, definition, &ty.args);
                found.extend(ty.map(|ty| (at, ty)));
            }
        }
    }
    found
}
