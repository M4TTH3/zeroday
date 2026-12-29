//! Finds out what methods are with an index, a file from a program that knows all types.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::Serialize;
use zeroday_ast::{KnownMethods, NameAt, Tree};
use zeroday_scip::{Document, Index, PartKind, SymbolId};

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

/// A method or function, as an index names it.
struct Function {
    name: String,
    package: String,
    /// Whether this is what a trait asks for, and any type can have its own.
    is_of_trait: bool,
}

/// Looks up every method of the files. An index of other code would send us to the
/// wrong places, so files that do not fit it are left out.
pub fn look_up(index: &Index, files: &[(String, Tree)]) -> Indexed {
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    numbers.extend(files.iter().zip(0..).map(|((path, _), n)| (&**path, n)));
    let mut functions: HashMap<SymbolId, Option<Function>> = HashMap::new();
    let mut defined: HashMap<SymbolId, Vec<NameAt>> = HashMap::new();
    let mut uses = Vec::new();
    let mut result = Indexed::default();
    for document in &index.documents {
        let Some(&file) = numbers.get(&*document.path) else {
            continue;
        };
        for name in &document.names {
            let function = || function(index, name.symbol);
            functions.entry(name.symbol).or_insert_with(function);
        }
        let Some(names) = names_in(document, file, &files[file].1, &functions) else {
            result.problems.push(Problem {
                path: document.path.clone(),
                what: "is not the same as in the index, so the index was not used for it"
                    .to_owned(),
            });
            continue;
        };
        result.used.files += 1;
        for (at, symbol, is_definition) in names {
            match is_definition {
                true => defined.entry(symbol).or_default().push(at),
                false => uses.push((at, symbol)),
            }
        }
    }
    if result.used.files == 0 && result.problems.is_empty() {
        result.problems.push(Problem::anywhere(
            "the index has none of these files. Make it in the folder that you scan".to_owned(),
        ));
    }

    let known = |symbol: &SymbolId| functions.get(symbol)?.as_ref();
    let own = defined.keys().filter_map(known);
    let own: HashSet<&str> = own.map(|function| &*function.package).collect();
    for (at, symbol) in uses {
        let places = defined.get(&symbol);
        let is_of_library = known(&symbol)
            .is_some_and(|function| !function.is_of_trait && !own.contains(&*function.package));
        // Otherwise it is one of yours that we cannot see, for example from a macro. Or
        // a trait of a library asks for it, and then your own types can have it.
        if places.is_some() || is_of_library {
            let places = places.cloned().unwrap_or_default();
            result.methods.add(at, places);
        }
    }
    result.used.methods = result.methods.len();
    result
}

/// The functions that a file names. `None` if it is not the code that the index was
/// made from.
fn names_in(
    document: &Document,
    file: usize,
    tree: &Tree,
    functions: &HashMap<SymbolId, Option<Function>>,
) -> Option<BTreeSet<(NameAt, SymbolId, bool)>> {
    /// Macros can move a few names, and `use a as b` gives them another one. In code that somebody changed, most of what comes
    /// after the change is wrong.
    const MOST_THAT_FIT: usize = 20;

    let mut wrong = 0;
    let mut names = BTreeSet::new();
    for name in &document.names {
        let Some(function) = &functions[&name.symbol] else {
            continue;
        };
        let place = document.place(name, tree.source(), tree.line_starts());
        let text = place.clone().map(|place| &tree.source()[place]);
        match (place, text.map(|text| text.trim_start_matches("r#"))) {
            (Some(place), Some(text)) if text == function.name => {
                let byte = place.start as u32;
                names.insert((NameAt { file, byte }, name.symbol, name.is_definition));
            }
            // `a + b` is a call to `add`, and `.await` one to `poll`.
            (Some(_), Some(text)) if is_operator(text) => {}
            _ => wrong += 1,
        }
    }
    (wrong * MOST_THAT_FIT <= names.len()).then_some(names)
}

fn is_operator(text: &str) -> bool {
    text == "await"
        || !text.is_empty() && text.chars().all(|c| c.is_ascii_punctuation() && c != '_')
}

/// `None` for a symbol that is something else. In an index of rust-analyzer, a method of
/// a type is `impl#[Db]find().`, and one that a trait asks for is `Store#find().`.
fn function(index: &Index, symbol: SymbolId) -> Option<Function> {
    let symbol = index.symbol(symbol)?;
    let (last, before) = symbol.parts.split_last()?;
    (last.kind == PartKind::Method).then(|| Function {
        name: last.name.clone(),
        is_of_trait: before.last().is_some_and(|p| p.kind == PartKind::Type),
        package: symbol.package,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = "../system-tests/tests/fixtures/index";

    /// Uses the index of the system tests on other code.
    fn try_on(path: &str, change: impl Fn(String) -> String) -> Indexed {
        let index = Index::read(&std::fs::read(format!("{FOLDER}/index.scip")).unwrap());
        let code = std::fs::read_to_string(format!("{FOLDER}/src/lib.rs")).unwrap();
        let tree = zeroday_rust::read(change(code));
        look_up(&index.unwrap(), &[(path.to_owned(), tree)])
    }

    #[test]
    fn the_same_code_is_explained() {
        let found = try_on("src/lib.rs", |code| code);
        assert_eq!(found.problems, []);
        assert_eq!(found.used.files, 1);
        assert_eq!(found.used.methods, found.methods.len());
        assert!(found.methods.len() > 5);
    }

    #[test]
    fn a_small_change_at_the_end_is_fine() {
        let found = try_on("src/lib.rs", |code| code.replace("let to = make!(to);", ""));
        assert_eq!(found.used.files, 1);
    }

    #[test]
    fn other_code_is_left_alone() {
        let found = try_on("src/lib.rs", |code| format!("\n{code}"));
        assert!(found.methods.is_empty());
        assert_eq!(found.problems[0].path, "src/lib.rs");
        assert!(
            found.problems[0]
                .what
                .contains("not the same as in the index")
        );

        let found = try_on("src/main.rs", |code| code);
        assert!(found.methods.is_empty());
        assert!(found.problems[0].what.contains("none of these files"));
    }
}
