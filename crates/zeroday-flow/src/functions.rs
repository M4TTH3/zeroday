//! Tells which types only hold functions, such as `HashMap<String, Box<dyn Fn(&str)>>`.

use zeroday_ast::{Kind, Place, Project};

use crate::library;

/// Whether nothing but functions is in a value of a type. The keys of a map do not count.
pub fn is_all_that_is_in(project: &Project, ty: Place) -> bool {
    /// How many names and containers can be around the function.
    const MAX_AROUND: usize = 20;
    /// How many definitions one name can have, as with a `#[cfg(unix)]` before each. This is
    /// asked for each field of the project, so with more, it says no.
    const MAX_SAME: usize = 100;

    let mut place = ty;
    for _ in 0..MAX_AROUND {
        let file = project.file(place.file);
        place = match file.tree.kind(place.node) {
            Kind::Other {
                name: "function_type",
                ..
            } => return true,
            // `dyn Fn(u8) + Send`
            Kind::Other {
                name: "bounded_type" | "dyn",
                children,
            } => match children.first() {
                Some(&node) => Place { node, ..place },
                None => return false,
            },
            Kind::NamedType { types, .. } => {
                let names = file.names.globals(place.node);
                let name = file.tree.kind(place.node).name();
                let name = name.map(|name| file.tree.text(name));
                let same = names.iter().map(|name| project.defined(name).len());
                if same.sum::<usize>() > MAX_SAME {
                    return false;
                }
                let mut defined = names.iter().flat_map(|name| project.defined(name));
                let alias =
                    defined.find_map(|&at| match *project.file(at.file).tree.kind(at.node) {
                        Kind::TypeAlias { ty, .. } => Some(Place { node: ty, ..at }),
                        _ => None,
                    });
                let is_own = names.iter().any(|name| project.is_own(name));
                match (alias, types.last()) {
                    (Some(alias), _) => alias,
                    (None, Some(&node))
                        if !is_own
                            && name.is_some_and(|name| {
                                library::holds_others(project.libraries(), name)
                            }) =>
                    {
                        Place { node, ..place }
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether only functions are in the field of `struct A { b: TYPE }`.
    fn only_has_functions(ty: &str) -> bool {
        let code = format!(
            "use std::collections::HashMap;
            type Run = Box<dyn Fn(u8) -> String + Send + Sync>;
            type Named = (String, Run);
            struct Entry {{ run: Run }}
            struct Mutex<T> {{ of: T, name: String }}
            struct A {{ b: {ty} }}"
        );
        let tree = zeroday_rust::read(code);
        let project = Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            Vec::new(),
            zeroday_libraries::known(),
        );
        let (file, found) = project.files().next().unwrap();
        let fields = found
            .tree
            .nodes()
            .filter_map(|id| match *found.tree.kind(id) {
                Kind::FieldDef { ty, .. } => Some(ty),
                _ => None,
            });
        let node = fields.last().unwrap();
        is_all_that_is_in(&project, Place { file, node })
    }

    #[test]
    fn functions_in_containers() {
        for ty in [
            "fn(u8)",
            "Run",
            "Vec<Run>",
            "Option<Box<dyn FnMut(&str)>>",
            "Box<dyn Fn(A) -> Pin<Box<dyn Future<Output = u8> + Send>> + Send + Sync>",
            "Arc<RwLock<HashMap<String, Run>>>",
        ] {
            assert!(only_has_functions(ty), "{ty}");
        }
    }

    /// Each field went through all of them, and that 20 times.
    #[test]
    fn a_name_can_have_very_many_definitions() {
        let types = "struct Same; ".repeat(2_000) + "type Same = Same;";
        let fields: String = (0..2_000).map(|n| format!("f{n}: Same, ")).collect();
        let tree = zeroday_rust::read(format!("{types} struct All {{ {fields} }}"));
        let project = Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            Vec::new(),
            zeroday_libraries::known(),
        );
        let (file, found) = project.files().next().unwrap();
        let start = zeroday_rust::thread_time();
        for node in found.tree.nodes() {
            if let Kind::FieldDef { ty, .. } = *found.tree.kind(node) {
                assert!(!is_all_that_is_in(&project, Place { file, node: ty }));
            }
        }
        let time = zeroday_rust::thread_time() - start;
        assert!(time.as_secs() < 2, "{time:?}");
    }

    #[test]
    fn data_next_to_a_function() {
        for ty in [
            "String",
            "Vec<Entry>",
            "Vec<(String, Run)>",
            "Vec<Named>",
            "Unknown<Run>",
            // This one is not from the library.
            "Mutex<Run>",
        ] {
            assert!(!only_has_functions(ty), "{ty}");
        }
    }
}
