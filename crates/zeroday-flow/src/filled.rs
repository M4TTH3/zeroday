//! Data that one function puts into a field and another one reads, if nobody has to call both.
//!
//! In a library, `Header::read` puts a number of a file into `self.end`, and `Header::size` reads
//! it. Only the users of the library call the two. With [`Taint::through_fields`], everything
//! that gets a `Header` gets what any function puts into one.
//!
//! [`Taint::through_fields`]: crate::Taint::through_fields

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use zeroday_ast::{File, Kind, NodeId, Place, Project, TUPLE, Type};

use crate::fields::{Fields, Path};
use crate::follow::Summary;
use crate::marks::{Label, Mark};
use crate::route::Trail;

/// What is in the fields of the project's own types, by their full names. Each field has the
/// shortest way to it.
#[derive(Default)]
pub struct Filled(HashMap<String, Vec<(Path, Trail)>>);

impl Filled {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds what a function puts into the fields of its result and of its inputs.
    pub fn add(&mut self, project: &Project, fields: &Fields, function: Place, summary: &Summary) {
        let file = project.file(function.file);
        let Kind::Function { params, result, .. } = file.tree.kind(function.node) else {
            return;
        };
        let place = |node| Place { node, ..function };
        if summary.result.iter().next().is_some() {
            let ty = result.and_then(|ty| project.written_type(place(ty)));
            let types = own_types(project, fields, ty.as_ref());
            for (_, mark, trail) in summary.result.iter() {
                self.put(project, fields, &types, mark, trail);
            }
        }
        for (input, mark, trail) in summary.changes.iter() {
            let ty = params
                .get(input)
                .and_then(|&param| input_type(project, file, place(param)));
            let types = own_types(project, fields, ty.as_ref());
            self.put(project, fields, &types, mark, trail);
        }
    }

    /// Adds one mark on a value with these types in it, for each of them that has the field. For
    /// a mark on `page.head.end`, that is the `Page` and the `Head`.
    fn put(
        &mut self,
        project: &Project,
        fields: &Fields,
        types: &[(Path, String)],
        mark: Mark,
        trail: &Trail,
    ) {
        if !matches!(mark.label, Label::Source(_)) {
            return;
        }
        let rest = |at: Path, types: &[(Path, String)]| {
            let types = types.iter();
            let rest =
                types.filter_map(|(start, name)| Some((fields.after(at, *start)?, name.clone())));
            rest.collect::<Vec<_>>()
        };
        let mut todo = rest(mark.at, types);
        while let Some((at, name)) = todo.pop() {
            // If we do not know which field it is, that would be too much.
            let Some(&first) = at.parts().first().filter(|_| !at.is_error()) else {
                continue;
            };
            let first = Path::of(first);
            let ty = field_type(project, fields, &name, first);
            let inner = own_types(project, fields, ty.as_ref());
            todo.extend(
                fields
                    .after(at, first)
                    .map_or(Vec::new(), |at| rest(at, &inner)),
            );
            let known = self.0.entry(name).or_default();
            match known.iter_mut().find(|(path, _)| *path == at) {
                Some((_, known)) if trail.len() < known.len() => *known = trail.clone(),
                Some(_) => {}
                None => known.push((at, trail.clone())),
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

    /// What is in the fields of an input. `None` if there is nothing.
    pub fn of_input(
        &self,
        project: &Project,
        fields: &Fields,
        param: Place,
    ) -> Option<Vec<(Path, Trail)>> {
        if self.is_empty() {
            return None;
        }
        let ty = input_type(project, project.file(param.file), param);
        let mut found = Vec::new();
        for (start, name) in own_types(project, fields, ty.as_ref()) {
            let known = self.0.get(&name).into_iter().flatten();
            found.extend(known.map(|(at, trail)| (start.then(*at), trail.clone())));
        }
        Some(found).filter(|found| !found.is_empty())
    }
}

/// The type of an input, also for `self`.
fn input_type(project: &Project, file: &File, param: Place) -> Option<Type> {
    let tree = &file.tree;
    let is_impl = |id: NodeId| match *tree.kind(id) {
        Kind::Impl { target, .. } => Some(target),
        _ => None,
    };
    let ty = match *tree.kind(param.node) {
        Kind::Param { ty: Some(ty), .. } => ty,
        Kind::Param { pattern, .. } if tree.is_self_name(pattern) => {
            tree.around(param.node).find_map(is_impl)?
        }
        _ => return None,
    };
    project.written_type(Place { node: ty, ..param })
}

/// The type of a field, for its part of the way.
fn field_type(project: &Project, fields: &Fields, owner: &str, field: Path) -> Option<Type> {
    project.defined(owner).iter().find_map(|&at| {
        let tree = &project.file(at.file).tree;
        let Kind::TypeDef { parts, .. } = tree.kind(at.node) else {
            return None;
        };
        parts.iter().enumerate().find_map(|(number, &part)| {
            let Kind::FieldDef { name, ty } = *tree.kind(part) else {
                return None;
            };
            let name = name.map_or(number.to_string(), |name| tree.text(name).to_owned());
            let known = fields.part_of([owner.to_owned()].iter(), &name);
            let is_it = fields.after(field, known).is_some();
            is_it.then(|| project.written_type(Place { node: ty, ..at }))?
        })
    })
}

/// The types of the project in a type, each with the way to it. That is `.1` for the `Head` in
/// `(usize, Head)`, and nothing for the one in `Vec<Head>`, which has the fields of a `Head` for us.
fn own_types(project: &Project, fields: &Fields, ty: Option<&Type>) -> Vec<(Path, String)> {
    let mut found = Vec::new();
    let mut todo: Vec<(Path, &Type)> = ty.map(|ty| (Path::WHOLE, ty)).into_iter().collect();
    while let Some((at, ty)) = todo.pop() {
        if project.is_own(&ty.name) {
            found.push((at, ty.name.clone()));
            continue;
        }
        let last = ty.name.rsplit("::").next().unwrap_or_default();
        let count = ty.args.len();
        todo.extend(ty.args.iter().enumerate().map(|(number, inner)| {
            let step = match (last, number) {
                ("IResult", 2) | ("Result", 1) => Path::ERROR,
                // `nom` gives back the rest of the input too, as in `Ok((rest, head))`.
                ("IResult", _) => fields.in_tuple(number, 2),
                (TUPLE, _) => fields.in_tuple(number, count),
                _ => Path::WHOLE,
            };
            (at.then(step), inner)
        }));
    }
    found
}
