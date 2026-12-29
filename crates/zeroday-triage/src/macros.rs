//! Finds what the macros of a project can write, as far as somebody can see that.

use zeroday_ast::{Kind, Place, Project};

/// The project's own macros that write code for a type or trait, as in `make_parser!(Name);` or
/// if there is an `impl Show for Name` in one. With the places that call them.
pub fn macros_for(project: &Project, definition: Place) -> Vec<Place> {
    let name = project.name_of(definition).unwrap_or_default();
    let mut found = Vec::new();
    for &at in project.hidden().outside_functions(name) {
        let tree = &project.file(at.file).tree;
        match tree.kind(at.node) {
            Kind::Macro { path, .. } if is_item(project, at) => {
                let code = macro_code(project, Place { node: *path, ..at });
                if !code.is_empty() {
                    found.push(at);
                    found.extend(code);
                }
            }
            Kind::Other { name: kind, .. } if *kind == "macro_rules" => {
                let tokens = tree.tokens(tree.node(at.node).span);
                let mut words = tokens
                    .windows(2)
                    .map(|two| (tree.text(two[0]), tree.text(two[1])));
                if words.any(|two| {
                    two == ("for", name) || matches!(two, (word, "for" | "(" | "{") if word == name)
                }) {
                    found.push(at);
                }
            }
            _ => {}
        }
    }
    found
}

/// Whether a macro outside of functions gets this name, as in `make!(is_safe);` or
/// `make! { fn is_safe() {} }`. It can write something with that name. A call in there, such as
/// `is_safe(x)`, only uses it.
pub fn is_in_macro_call(project: &Project, name: &str) -> bool {
    let mut places = project.hidden().outside_functions(name).iter();
    places.any(|&at| {
        let tree = &project.file(at.file).tree;
        let is_call = matches!(tree.kind(at.node), Kind::Macro { .. });
        let tokens = tree.tokens(tree.node(at.node).span);
        let mut words = tokens.windows(3).map(|three| {
            let word = |number: usize| tree.text(three[number]);
            (word(0), word(1), word(2))
        });
        let is_new = |(before, word, after)| {
            word == name
                && match before {
                    "fn" => true,
                    "::" | "." => false,
                    _ => after != "(",
                }
        };
        is_call && is_item(project, at) && words.any(is_new)
    })
}

/// The macros outside of functions that get this name, each with its code if it is the
/// project's own. Also a `macro_rules` that has the name in it.
pub fn macros_with(project: &Project, name: &str) -> Vec<Place> {
    let mut found = Vec::new();
    for &at in project.hidden().outside_functions(name) {
        match project.file(at.file).tree.kind(at.node) {
            Kind::Macro { path, .. } if is_item(project, at) => {
                found.push(at);
                found.extend(macro_code(project, Place { node: *path, ..at }));
            }
            Kind::Other { name: kind, .. } if *kind == "macro_rules" => found.push(at),
            _ => {}
        }
    }
    found
}

/// Whether some code is in no function.
pub fn is_item(project: &Project, at: Place) -> bool {
    let tree = &project.file(at.file).tree;
    let is_function = |id| matches!(tree.kind(id), Kind::Function { .. });
    !tree.around(at.node).any(is_function)
}

/// Every `macro_rules` that the name of a macro can mean.
pub fn macro_code(project: &Project, path: Place) -> Vec<Place> {
    let tree = &project.file(path.file).tree;
    let name = tree.kind(path.node).name().map(|name| tree.text(name));
    let names = project.full_names(path);
    // It can have another name here.
    let last = names.iter().filter_map(|name| name.rsplit("::").next());
    let code = last.chain(name).flat_map(|name| project.macros(name));
    code.copied().collect()
}
