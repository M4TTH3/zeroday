//! Data that one function puts into a field and another one reads, if nobody has to call both.
//!
//! In a library, `Header::read` puts a number of a file into `self.end`, and `Header::size` reads
//! it. Only the users of the library call the two. With [`Taint::through_fields`], everything
//! that gets a `Header` gets what any function puts into one. That is also so for a `Vec<Header>`
//! and for a `File` with a `Header` in it.
//!
//! [`Taint::through_fields`]: crate::Taint::through_fields

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use zeroday_ast::{Kind, NodeId, Place, Project, TUPLE, Type};

use crate::fields::{Fields, Path};
use crate::follow::Summary;
use crate::library;
use crate::marks::{Label, Mark};
use crate::route::Trail;

/// The fields with data, and the shortest way to each.
type Ways = Vec<(Path, Trail)>;

/// What is in the fields of the project's own types, by their full names.
#[derive(Default)]
pub struct Filled(HashMap<String, Ways>);

impl Filled {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds what a function puts into the fields of its result and of its inputs, and what is in
    /// the values that it gives away.
    pub fn add(&mut self, project: &Project, fields: &Fields, function: Place, summary: &Summary) {
        let tree = &project.file(function.file).tree;
        let types_of = |node: NodeId| types_at(project, fields, Place { node, ..function });
        if let Kind::Function { params, result, .. } = tree.kind(function.node) {
            let types = result.map(types_of).unwrap_or_default();
            for (_, mark, trail) in summary.result.iter() {
                self.put_all(&types, mark, trail, fields);
            }
            let types: Vec<_> = params.iter().map(|&param| types_of(param)).collect();
            for (input, mark, trail) in summary.changes.iter() {
                let types = types.get(input).map_or(&[][..], Vec::as_slice);
                self.put_all(types, mark, trail, fields);
            }
        }
        for (ty, given) in &summary.given_away {
            for (_, mark, trail) in given.iter() {
                self.put(ty, mark, trail);
            }
        }
    }

    /// Adds what a mark of a value says about the own types in there.
    fn put_all(&mut self, types: &[(Path, String)], mark: Mark, trail: &Trail, fields: &Fields) {
        for (at, ty) in types {
            if let Some(mark) = mark.read(*at, fields) {
                self.put(ty, mark, trail);
            }
        }
    }

    fn put(&mut self, ty: &str, mark: Mark, trail: &Trail) {
        // If we do not know which field it is, that would be too much. An error is a part of a
        // `Result`, and not of what is in the `Ok`.
        let at = mark.at;
        let is_field = !at.parts().is_empty() && !at.is_answer() && !at.is_error();
        // Otherwise a client leads to its answers, to the token in one of them, and from there to
        // everything that has a token.
        let is_field = is_field && !trail.is_vague();
        if !is_field || !matches!(mark.label, Label::Source(_)) {
            return;
        }
        let ways = self.0.entry(ty.to_owned()).or_default();
        match ways.iter_mut().find(|(path, _)| *path == at) {
            Some((_, known)) if trail.len() < known.len() => *known = trail.clone(),
            Some(_) => {}
            None => ways.push((at, trail.clone())),
        }
    }

    /// Adds what is in the fields of a type that is in another one. If `Header` has data in its
    /// `end`, a `File` has it in `header.end`, and the other way round.
    pub fn spread(&mut self, all: &[Holder], fields: &Fields) {
        // A path has no more parts.
        for _ in 0..Path::MAX_PARTS {
            for Holder { outer, at, inner } in all {
                for (path, trail) in self.0.get(outer).cloned().unwrap_or_default() {
                    let mark = Mark::default().inside(path);
                    if let Some(mark) = mark.read(*at, fields) {
                        self.put(inner, mark, &trail);
                    }
                }
                for (path, trail) in self.0.get(inner).cloned().unwrap_or_default() {
                    let path = at.then(path);
                    if !path.is_vague() {
                        self.put(outer, Mark::default().inside(path), &trail);
                    }
                }
            }
        }
    }

    /// Adds the fields that are not known yet. Says whether there are any.
    pub fn add_new(&mut self, other: Filled) -> bool {
        let mut is_new = false;
        for (name, fields) in other.0 {
            match self.0.entry(name) {
                Entry::Vacant(place) => {
                    place.insert(fields);
                    is_new = true;
                }
                Entry::Occupied(mut known) => {
                    let known = known.get_mut();
                    let count = known.len();
                    let new = |(path, _): &(Path, Trail)| known.iter().all(|(at, _)| at != path);
                    let fields: Vec<_> = fields.into_iter().filter(new).collect();
                    known.extend(fields);
                    is_new |= known.len() > count;
                }
            }
        }
        is_new
    }

    /// What is in the fields of an input, or of what has a type in the code. `None` if there is
    /// nothing.
    pub fn of_input(&self, project: &Project, fields: &Fields, param: Place) -> Option<Ways> {
        if self.is_empty() {
            return None;
        }
        let mut found = Ways::new();
        for (at, ty) in types_at(project, fields, param) {
            let ways = self.0.get(&ty).into_iter().flatten();
            let ways = ways.map(|(path, trail)| (at.then(*path), trail.clone()));
            found.extend(ways.filter(|(path, _)| !path.is_vague()));
        }
        (!found.is_empty()).then_some(found)
    }
}

/// A field of an own type that has another one in it, such as the `header` in
/// `struct File { header: Header }`.
pub struct Holder {
    outer: String,
    at: Path,
    inner: String,
}

/// All fields of the project with an own type in them.
pub fn holders(project: &Project, fields: &Fields) -> Vec<Holder> {
    let mut found = Vec::new();
    for (id, file) in project.files() {
        let tree = &file.tree;
        for node in tree.nodes() {
            let Kind::TypeDef { parts, .. } = tree.kind(node) else {
                continue;
            };
            for outer in file.names.globals(tree.name_node(node)) {
                for (number, &part) in parts.iter().enumerate() {
                    let at = |name: &str| fields.part_of(std::iter::once(outer), name);
                    let at = match tree.kind(part) {
                        Kind::FieldDef { name, .. } => match name {
                            Some(name) => at(tree.text(*name)),
                            None => fields.in_tuple(number, parts.len()),
                        },
                        _ => continue,
                    };
                    let place = Place {
                        file: id,
                        node: part,
                    };
                    let types = types_at(project, fields, place).into_iter();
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

/// The same as [`own_types`], for an input or for a type in the code.
fn types_at(project: &Project, fields: &Fields, place: Place) -> Vec<(Path, String)> {
    let ty = project.outer_type_of(place);
    ty.map_or_else(Vec::new, |ty| own_types(project, fields, &ty))
}

/// The full names of the project's own types that somebody gets with another type, and where they
/// are in it. That is an `App` for a `State<Arc<App>>`, with the same way to its fields, and so it
/// is for the pages of a `Vec<Page>`.
pub fn own_types(project: &Project, fields: &Fields, ty: &Type) -> Vec<(Path, String)> {
    /// Real types have one or two.
    const MAX_TYPES: usize = 20;

    let mut found = Vec::new();
    let mut todo = vec![(Path::WHOLE, ty)];
    while let Some((at, ty)) = todo.pop()
        && found.len() < MAX_TYPES
    {
        let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
        let in_tuple = |(number, arg)| {
            let place = fields.in_tuple(number, ty.args.len());
            (at.then(place), arg)
        };
        if at.is_vague() {
            // The tuple is too long to tell its parts apart.
            continue;
        }
        if project.is_own(&ty.name) {
            found.push((at, ty.name.clone()));
        } else if ty.name == TUPLE {
            todo.extend(ty.args.iter().enumerate().map(in_tuple));
        } else if library::is_a_map(&ty.name) {
            // The same as for a list of pairs.
            todo.extend(ty.args.iter().take(2).enumerate().map(in_tuple));
        } else if last == "IResult" {
            // `nom` gives the rest of the input too, as in `Ok((rest, header))`.
            let place = at.then(fields.in_tuple(1, 2));
            todo.extend(ty.args.get(1).map(|arg| (place, arg)));
        } else if matches!(last, "BTreeMap" | "HashMap" | "IndexMap") {
            // Without its import, nobody knows that it is a map, and `all["a"]` is like `all`.
            todo.extend(ty.args.get(1).map(|arg| (at, arg)));
        } else if library::gives_what_it_holds(last) || library::is_a_list(last) {
            todo.extend(ty.args.first().map(|arg| (at, arg)));
            let error = ty.args.get(1).filter(|_| last == "Result");
            todo.extend(error.map(|arg| (at.then(Path::ERROR), arg)));
        }
    }
    found
}
