//! Data that one function puts into a field and another one reads, if nobody has to call both.
//!
//! In a library, `Header::read` puts a number of a file into `self.end`, and `Header::size` reads
//! it. Only the users of the library call the two. With [`Taint::through_fields`], everything
//! that gets a `Header` gets what any function puts into one.
//!
//! [`Taint::through_fields`]: crate::Taint::through_fields

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use zeroday_ast::{File, Kind, NodeId, Place, Project};

use crate::fields::Path;
use crate::follow::Summary;
use crate::marks::{Label, Mark};
use crate::route::Trail;

/// A type that is or gives the value in it. The way to a field is the same in all of them.
const POINTERS: &[&str] = &["Arc", "Box", "Rc"];
const RESULTS: &[&str] = &["Arc", "Box", "Option", "Rc", "Result"];

/// What is in the fields of the project's own types, by their full names. Each field has the
/// shortest way to it.
#[derive(Default)]
pub struct Filled(HashMap<String, Vec<(Path, Trail)>>);

impl Filled {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds what a function puts into the fields of its result and of its inputs.
    pub fn add(&mut self, project: &Project, function: Place, summary: &Summary) {
        let file = project.file(function.file);
        let Kind::Function { params, result, .. } = file.tree.kind(function.node) else {
            return;
        };
        for (_, mark, trail) in summary.result.iter() {
            let ty = result.and_then(|ty| inside(file, ty, RESULTS));
            self.put(
                project,
                ty.map_or(&[], |ty| file.names.globals(ty)),
                mark,
                trail,
            );
        }
        for (input, mark, trail) in summary.changes.iter() {
            let names = params
                .get(input)
                .map_or(&[][..], |&param| input_type(file, param));
            self.put(project, names, mark, trail);
        }
    }

    fn put(&mut self, project: &Project, types: &[String], mark: Mark, trail: &Trail) {
        // If we do not know which field it is, that would be too much.
        let is_field = !mark.at.parts().is_empty() && !mark.at.is_answer();
        if !is_field || !matches!(mark.label, Label::Source(_)) {
            return;
        }
        for name in types.iter().filter(|name| project.is_own(name)) {
            let fields = self.0.entry(name.clone()).or_default();
            match fields.iter_mut().find(|(path, _)| *path == mark.at) {
                Some((_, known)) if trail.len() < known.len() => *known = trail.clone(),
                Some(_) => {}
                None => fields.push((mark.at, trail.clone())),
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

    /// What is in the fields of an input.
    pub fn of_input(&self, file: &File, param: NodeId) -> Option<&[(Path, Trail)]> {
        if self.is_empty() {
            return None;
        }
        let mut names = input_type(file, param).iter();
        names.find_map(|name| self.0.get(name)).map(Vec::as_slice)
    }
}

/// The full names of the type of an input, also for `self`.
fn input_type(file: &File, param: NodeId) -> &[String] {
    let tree = &file.tree;
    let ty = match *tree.kind(param) {
        Kind::Param { ty: Some(ty), .. } => inside(file, ty, POINTERS),
        Kind::Param {
            pattern, ty: None, ..
        } if tree.is_self_name(pattern) => tree.around(param).find_map(|id| match *tree.kind(id) {
            Kind::Impl { target, .. } => Some(target),
            _ => None,
        }),
        _ => None,
    };
    ty.map_or(&[], |ty| file.names.globals(ty))
}

/// The `Header` in a type such as `Result<Header, Error>`.
fn inside(file: &File, mut ty: NodeId, wrappers: &[&str]) -> Option<NodeId> {
    let tree = &file.tree;
    while let Kind::NamedType { types, .. } = tree.kind(ty) {
        let name = tree.text(tree.kind(ty).name()?);
        // Many projects have a `type Result<T>` of their own, so this only goes by the name.
        match types.first() {
            Some(&first) if wrappers.contains(&name) => ty = first,
            _ => return Some(ty),
        }
    }
    None
}
