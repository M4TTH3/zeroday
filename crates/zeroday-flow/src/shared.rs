//! Finds the types that can change without `mut`, such as a struct with a `Mutex`.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{Kind, Place, Project};

use crate::library;

/// The project's own types that have something like a `Mutex` in them, also
/// inside another type.
#[derive(Debug, Default)]
pub struct SharedTypes(HashSet<String>);

impl SharedTypes {
    pub fn of(project: &Project) -> Self {
        let files: Vec<_> = project.files().collect();
        // Each type, with the types of its fields.
        let types = files.par_iter().flat_map_iter(|&(_, file)| {
            let types = file.names.definitions().iter().filter(|&&node| {
                matches!(
                    file.tree.kind(node),
                    Kind::TypeDef { .. } | Kind::TypeAlias { .. }
                )
            });
            types.map(move |&node| {
                let names = file.names.globals(file.tree.name_node(node));
                let inside = file.tree.inside(node);
                let fields: Vec<&String> = inside
                    .filter(|&id| matches!(file.tree.kind(id), Kind::NamedType { .. }))
                    .flat_map(|id| file.names.globals(id))
                    .collect();
                (names, fields)
            })
        });
        let mut users: HashMap<&str, Vec<&String>> = HashMap::new();
        let mut todo = Vec::new();
        for (names, fields) in types.collect::<Vec<_>>() {
            for field in fields {
                let last = field.rsplit("::").next().unwrap_or(field);
                if library::is_shared(last) {
                    todo.extend(names);
                }
                if project.is_own(field) {
                    users.entry(field).or_default().extend(names);
                }
            }
        }
        let mut found = HashSet::new();
        while let Some(name) = todo.pop() {
            if found.insert(name.clone()) {
                todo.extend(users.get(name.as_str()).into_iter().flatten());
            }
        }
        SharedTypes(found)
    }

    /// Whether a value can be changed by a function that only gets `&value`.
    pub fn has(&self, project: &Project, value: Place) -> bool {
        let ty = project.type_of(value);
        ty.is_some_and(|ty| {
            ty.with_target().any(|ty| {
                let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
                self.0.contains(&ty.name) || library::is_shared(last)
            })
        })
    }
}
