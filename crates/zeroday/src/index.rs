//! Finds out what methods are with an index, a file from a program that knows all types.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::Serialize;
use zeroday_ast::{KnownMethods, NameAt, Tree};
use zeroday_rust::{Method, MethodOf};
use zeroday_scip::{Document, Index, SymbolId};

use crate::problem::Problem;

/// How much of an index was used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Used {
    /// Files that it knows.
    pub files: usize,
    /// Calls of methods in them that it can explain.
    pub methods: usize,
}

/// What an index says about these files.
#[derive(Default)]
pub struct Indexed {
    pub methods: KnownMethods,
    pub used: Used,
    pub problems: Vec<Problem>,
}

/// A name that calls a function, or defines one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Named {
    at: NameAt,
    symbol: SymbolId,
    is_definition: bool,
}

/// Looks up every method of the files. There can be several indexes, one for each set of
/// features.
pub fn look_up(indexes: &[Index], files: &[(String, Tree)]) -> Indexed {
    let mut result = Indexed::default();
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    numbers.extend(files.iter().zip(0..).map(|((path, _), n)| (&**path, n)));
    // A use is `None` here if one of them cannot say what it is.
    let mut all: HashMap<NameAt, Option<Vec<NameAt>>> = HashMap::new();
    let mut known_files = HashSet::new();
    let mut other_files = BTreeSet::new();
    for index in indexes {
        let methods: HashMap<SymbolId, Method> = methods(index);
        let mut names = Vec::new();
        for document in &index.documents {
            let Some(&file) = numbers.get(&*document.path) else {
                continue;
            };
            // An index of other code would send us to the wrong places.
            match names_in(document, file, &files[file].1, &methods) {
                Some(found) => {
                    known_files.insert(file);
                    names.extend(found);
                    for at in definitions(document, file, &files[file].1) {
                        result.methods.saw(at);
                    }
                }
                None => {
                    other_files.insert(file);
                }
            }
        }
        for (used, defined) in uses(index, &methods, &names) {
            let known = all.entry(used).or_insert_with(|| Some(Vec::new()));
            match (known.as_mut(), defined) {
                (Some(known), Some(defined)) => known.extend(defined),
                _ => *known = None,
            }
        }
    }
    result.problems = other_files
        .iter()
        .map(|&file| Problem {
            path: files[file].0.clone(),
            what: "is not the same as in the index, so the index was not used for it".to_owned(),
        })
        .collect();
    if known_files.is_empty() && result.problems.is_empty() && !indexes.is_empty() {
        result.problems.push(Problem::anywhere(
            "the index has none of these files. Make it in the folder that you scan".to_owned(),
        ));
    }
    for (used, defined) in all {
        if let Some(defined) = defined {
            result.methods.add(used, &defined);
        }
    }
    result.used = Used {
        files: known_files.len(),
        methods: result.methods.len(),
    };
    result
}

/// Where a file defines something that the index knows.
fn definitions<'a>(
    document: &'a Document,
    file: usize,
    tree: &'a Tree,
) -> impl Iterator<Item = NameAt> + 'a {
    let names = document.names.iter().filter(|name| name.is_definition);
    let places = names.filter_map(|name| document.place(name, tree.source(), tree.line_starts()));
    places.map(move |place| NameAt {
        file,
        byte: place.start as u32,
    })
}

/// Every function and method that an index has a name for.
fn methods(index: &Index) -> HashMap<SymbolId, Method> {
    let names = index.documents.iter().flat_map(|document| &document.names);
    let symbols: HashSet<SymbolId> = names.map(|name| name.symbol).collect();
    let method = |id: SymbolId| Some((id, Method::read(index.symbol(id)?)?));
    symbols.into_iter().filter_map(method).collect()
}

/// For each use of a method, the places that define it. That is none for a library, and
/// `None` if we cannot tell.
fn uses<'a>(
    index: &'a Index,
    methods: &'a HashMap<SymbolId, Method>,
    names: &'a [Named],
) -> impl Iterator<Item = (NameAt, Option<Vec<NameAt>>)> + 'a {
    // This also counts files that we did not use. Their code is yours too.
    let defined = index.documents.iter().flat_map(|document| &document.names);
    let defined = defined.filter(|name| name.is_definition);
    let symbols: HashSet<SymbolId> = defined.map(|name| name.symbol).collect();
    let packages = symbols.iter().filter_map(|&id| index.symbol(id));
    let own: HashSet<String> = packages.map(|symbol| symbol.package).collect();
    let is_added = |method: &&Method| {
        own.contains(&method.package) && matches!(method.of, MethodOf::TraitImpl { .. })
    };
    let added = methods.values().filter(is_added);
    let added: HashSet<&str> = added.map(|method| &*method.name).collect();

    let mut places: HashMap<SymbolId, Vec<NameAt>> = HashMap::new();
    for name in names.iter().filter(|name| name.is_definition) {
        places.entry(name.symbol).or_default().push(name.at);
    }
    let is_of_library = move |method: &Method| {
        !own.contains(&method.package)
            && match method.of {
                MethodOf::Itself => true,
                // Your own types can have one too.
                MethodOf::Trait => false,
                MethodOf::TraitImpl { is_around_another } => {
                    !is_around_another || !added.contains(&*method.name)
                }
            }
    };
    let uses = names.iter().filter(|name| !name.is_definition);
    uses.map(move |name| {
        let places = places.get(&name.symbol).cloned();
        // Without a place, it can be one of yours that a macro made.
        let is_of_library = || is_of_library(&methods[&name.symbol]).then(Vec::new);
        (name.at, places.or_else(is_of_library))
    })
}

/// The functions that a file names. `None` if it is not the code that the index was
/// made from.
fn names_in(
    document: &Document,
    file: usize,
    tree: &Tree,
    methods: &HashMap<SymbolId, Method>,
) -> Option<BTreeSet<Named>> {
    /// Macros can move a few names, and `use a as b` gives them another one. In code that
    /// somebody changed, most of what comes after the change is wrong.
    const MOST_THAT_FIT: usize = 20;

    let mut wrong = 0;
    let mut names = BTreeSet::new();
    for name in &document.names {
        let Some(method) = methods.get(&name.symbol) else {
            continue;
        };
        let place = document.place(name, tree.source(), tree.line_starts());
        let text = place.clone().map(|place| &tree.source()[place]);
        match (place, text) {
            (Some(place), Some(text)) if zeroday_rust::plain_name(text) == method.name => {
                let byte = place.start as u32;
                names.insert(Named {
                    at: NameAt { file, byte },
                    symbol: name.symbol,
                    is_definition: name.is_definition,
                });
            }
            (Some(_), Some(text)) if zeroday_rust::is_operator(text) => {}
            _ => wrong += 1,
        }
    }
    (wrong * MOST_THAT_FIT <= names.len()).then_some(names)
}

#[cfg(test)]
mod tests {
    use zeroday_ast::{Kind, NodeId, Place, Project};

    use super::*;

    const FOLDER: &str = "../system-tests/tests/fixtures/index";

    const FILES: [&str; 2] = ["src/lib.rs", "src/far.rs"];

    /// Uses the index of the system tests, on code that can be another version.
    fn try_on(change: impl Fn(&str, String) -> String) -> (Indexed, Vec<(String, Tree)>) {
        let index = Index::read(&std::fs::read(format!("{FOLDER}/index.scip")).unwrap());
        let files = FILES.map(|path| {
            let code = std::fs::read_to_string(format!("{FOLDER}/{path}")).unwrap();
            (path.to_owned(), zeroday_rust::read(change(path, code)))
        });
        (look_up(&[index.unwrap()], &files), files.into())
    }

    /// How many functions of the project each of these calls can go to. `None` if that is
    /// not known.
    fn targets<const N: usize>(
        change: impl Fn(&str, String) -> String,
        calls: [&str; N],
    ) -> [Option<usize>; N] {
        let (found, files) = try_on(change);
        let project =
            Project::with_known(files, Vec::new(), found.methods, zeroday_libraries::known());
        let (file, code) = project.files().next().unwrap();
        calls.map(|call| {
            let is_it = |&node: &NodeId| {
                let is_call = matches!(code.tree.kind(node), Kind::MethodCall { .. });
                is_call && code.tree.text(code.tree.node(node).span) == call
            };
            let node = code.tree.nodes().find(is_it).unwrap();
            Some(project.known_method(Place { file, node })?.len())
        })
    }

    #[test]
    fn the_same_code_is_explained() {
        let (found, _) = try_on(|_, code| code);
        assert_eq!(found.problems, []);
        assert_eq!(found.used.files, 2);
        assert_eq!(found.used.methods, found.methods.len());
        assert!(found.methods.len() > 10);
    }

    #[test]
    fn a_method_is_yours_or_of_a_library() {
        let known = targets(
            |_, code| code,
            ["db.send(&p.name)", "far.put(&p.name)", "to.send(&p.name)"],
        );
        assert_eq!(known, [Some(1), Some(1), Some(0)]);
        // `Box<W>` calls the `write_all` of what is in it. A macro can use code twice.
        let unknown = targets(
            |_, code| code,
            ["to.write_all(p.name.as_bytes())", "x.keep(&p.name)"],
        );
        assert_eq!(unknown, [None, None]);
    }

    #[test]
    fn a_small_change_at_the_end_is_fine() {
        let (found, _) = try_on(|_, code| code.replace("let far = make!(far::Far);", ""));
        assert_eq!(found.used.files, 2);
    }

    #[test]
    fn another_version_of_a_file_is_left_alone() {
        let shifted = |path: &str, code: String| match path {
            "src/far.rs" => format!("\n{code}"),
            _ => code,
        };
        let (found, _) = try_on(shifted);
        assert_eq!(found.used.files, 1);
        assert_eq!(found.problems.len(), 1);
        assert_eq!(found.problems[0].path, "src/far.rs");
        let what = &found.problems[0].what;
        assert!(what.contains("not the same as in the index"));
        // That does not make it a library.
        let known = targets(shifted, ["db.send(&p.name)", "far.put(&p.name)"]);
        assert_eq!(known, [Some(1), None]);
    }

    #[test]
    fn an_index_of_another_folder_is_a_problem() {
        let index = Index::read(&std::fs::read(format!("{FOLDER}/index.scip")).unwrap());
        let file = (
            "src/main.rs".to_owned(),
            zeroday_rust::read("fn f() {}".to_owned()),
        );
        let found = look_up(&[index.unwrap()], &[file]);
        assert!(found.methods.is_empty());
        assert!(found.problems[0].what.contains("none of these files"));
    }
}
