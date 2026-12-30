//! Which parts of a value a text such as `format!("{user:?}")` shows.

use std::collections::BTreeSet;

use zeroday_ast::{FormatPart, Kind, NodeId, Place, Project, Tree, Type};

/// The trait that puts an argument into a text, for each one that is in there.
pub fn in_macro(tree: &Tree, args: &[NodeId]) -> Vec<(usize, &'static str)> {
    let mut all = Vec::new();
    for number in 0..args.len() {
        for part in tree.format_parts(args, number) {
            if let FormatPart::Value {
                arg: Some(arg),
                style,
            } = part
            {
                all.push((
                    arg,
                    if style.contains('?') {
                        "Debug"
                    } else {
                        "Display"
                    },
                ));
            }
        }
    }
    all
}

/// For a value of your own type, the full name of that and the fields that its own `impl Debug`
/// or `impl Display` reads. `None` if it can show all of them, as after `#[derive(Debug)]`.
pub fn fields_in_text(
    project: &Project,
    value: Place,
    interface: &str,
) -> Option<(String, BTreeSet<String>)> {
    let ty = project.type_of(value)?;
    let ty = own_type(&ty);
    let name = format!("{}::fmt", ty.name);
    let functions = project.defined(&name).iter().filter(|function| {
        let tree = &project.file(function.file).tree;
        let around = tree.node(function.node).parent;
        let Some(&Kind::Impl {
            interface: Some(of),
            ..
        }) = around.map(|id| tree.kind(id))
        else {
            return false;
        };
        let of = tree.kind(of).name().map(|name| tree.text(name));
        of == Some(interface)
    });
    let [function] = functions.collect::<Vec<_>>()[..] else {
        return None;
    };
    let tree = &project.file(function.file).tree;
    Some((ty.name.clone(), read_from_self(tree, function.node)?))
}

/// The `User` in `Arc<Option<User>>`.
fn own_type(ty: &Type) -> &Type {
    let mut found = ty;
    loop {
        let target = found.with_target().last().unwrap_or(found);
        found = match (&*target.name, target.args.first()) {
            ("Option" | "Vec", Some(item)) => item,
            _ => return target,
        };
    }
}

/// The fields that a method reads. `None` if it does something else with `self`.
fn read_from_self(tree: &Tree, function: NodeId) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let Kind::Function {
        body: Some(body), ..
    } = tree.kind(function)
    else {
        return None;
    };
    for id in tree.inside(*body).filter(|&id| tree.is_self(id)) {
        let mut code = id;
        let mut parent = tree.node(code).parent?;
        while let Kind::Unary { .. } | Kind::Borrow { .. } = tree.kind(parent) {
            code = parent;
            parent = tree.node(code).parent?;
        }
        match tree.kind(parent) {
            Kind::Field { name, .. } => {
                names.insert(tree.text(*name).to_owned());
            }
            // `let Self { id, email: _ } = self;`
            Kind::Let { pattern, .. } => names.extend(read_by(tree, *pattern)?),
            _ => return None,
        }
    }
    Some(names)
}

/// The fields that a pattern such as `User { id, .. }` gives a name.
fn read_by(tree: &Tree, pattern: NodeId) -> Option<Vec<String>> {
    let Kind::Pattern {
        path: Some(_),
        parts,
    } = tree.kind(pattern)
    else {
        return None;
    };
    let text = |id: NodeId| tree.text(tree.node(id).span);
    let mut names = Vec::new();
    for (number, &part) in parts.iter().enumerate() {
        match tree.kind(part) {
            Kind::Named { value, .. } if text(*value) == "_" => {}
            Kind::Named { name, .. } => names.push(tree.text(*name).to_owned()),
            _ if text(part) == "_" => {}
            _ if text(part) == ".." => return Some(names),
            _ => names.push(number.to_string()),
        }
    }
    Some(names)
}
