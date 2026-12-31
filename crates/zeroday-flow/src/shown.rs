//! Which parts of a value a text such as `format!("{user:?}")` shows.

use zeroday_ast::{File, Kind, LIST, NodeId, Place, Project, Type};

use crate::fields::{Fields, Path};

mod by_attribute;

/// A field that a text shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// The full name of the struct, or of the case of an enum.
    pub owner: String,
    pub field: String,
    /// The type of the field and the trait that shows it, if nothing else happens to it.
    with: Option<(Place, &'static str)>,
}

/// The fields that your own `impl Debug` or `impl Display` shows of a type, or a macro such as
/// `#[error("no {name}")]`. For an enum, that is what the texts of all cases show. `None` if it can
/// be all of it, as after `#[derive(Debug)]`.
pub fn fields_in_text(project: &Project, ty: &Type, interface: &str) -> Option<Vec<Shown>> {
    if !project.is_own(&ty.name) {
        return None;
    }
    if interface == "Display" && own_impls(project, &ty.name, interface).is_empty() {
        return by_attribute::fields(project, &ty.name);
    }
    shown_by_hand(project, &ty.name, interface)
}

/// The fields that your own `impl Debug` or `impl Display` shows. `None` if there is none, or more
/// than one. Another build can also have a `#[derive(Debug)]`.
fn shown_by_hand(project: &Project, ty: &str, interface: &str) -> Option<Vec<Shown>> {
    let derives = |ty: &Place| {
        let tree = &project.file(ty.file).tree;
        let mut names = tree.derived(ty.node).into_iter();
        names.any(|id| tree.kind(id).name().map(|name| tree.text(name)) == Some(interface))
    };
    if project.defined(ty).iter().any(derives) {
        return None;
    }
    let [function] = own_impls(project, ty, interface)[..] else {
        return None;
    };
    read_from_self(project, function, ty)
}

/// The ways from a value to all that a text shows of it. After `#[error("no {0}")] Load(Fault)`,
/// that is what the text of a `Fault` shows. `None` if it can be all of it.
pub fn paths_in_text(
    project: &Project,
    fields: &Fields,
    value: Place,
    interface: &str,
) -> Option<Vec<Path>> {
    /// With more, the fields in a field no longer count by themselves.
    const MAX_PATHS: usize = 200;

    let ty = project.type_of(value)?;
    let mut todo = vec![(
        Path::WHOLE,
        fields_in_text(project, own_type(&ty), interface)?,
    )];
    let mut found = Vec::new();
    while let Some((start, shown)) = todo.pop() {
        for one in shown {
            let at = start.then(fields.part_of(std::iter::once(&one.owner), &one.field));
            let is_far = at.is_vague() || found.len() + todo.len() > MAX_PATHS;
            let inside = one.with.filter(|_| !is_far).and_then(|(ty, interface)| {
                let ty = project.written_type(ty)?;
                fields_in_text(project, own_type(&ty), interface)
            });
            match inside {
                Some(inside) => todo.push((at, inside)),
                None => found.push(at),
            }
        }
    }
    Some(found)
}

/// Whether `{:?}` shows each field of one of your own types with the `Debug` of the field, as
/// after `#[derive(Debug)]`.
pub fn is_derived(project: &Project, ty: &str, interface: &str) -> bool {
    interface == "Debug" && project.is_own(ty) && own_impls(project, ty, interface).is_empty()
}

/// The `fmt` of each `impl Debug` or `impl Display` that you wrote for a type.
fn own_impls(project: &Project, ty: &str, interface: &str) -> Vec<Place> {
    let name = format!("{ty}::fmt");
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
    functions.copied().collect()
}

/// The `User` in `Arc<Option<User>>`.
pub fn own_type(ty: &Type) -> &Type {
    let mut found = ty;
    loop {
        let target = found.with_target().last().unwrap_or(found);
        found = match (&*target.name, target.args.first()) {
            ("Option" | "Vec" | LIST, Some(item)) => item,
            _ => return target,
        };
    }
}

/// The fields that a method of a type reads. `None` if it does something else with `self`.
fn read_from_self(project: &Project, function: Place, ty: &str) -> Option<Vec<Shown>> {
    let file = project.file(function.file);
    let tree = &file.tree;
    let Kind::Function {
        body: Some(body), ..
    } = tree.kind(function.node)
    else {
        return None;
    };
    let mut found = Vec::new();
    for id in tree.inside(*body).filter(|&id| tree.is_self(id)) {
        let mut parent = tree.node(id).parent?;
        while let Kind::Unary { .. } | Kind::Borrow { .. } = tree.kind(parent) {
            parent = tree.node(parent).parent?;
        }
        let patterns = match tree.kind(parent) {
            Kind::Field { name, .. } => {
                found.push((ty.to_owned(), tree.text(*name).to_owned()));
                continue;
            }
            // `let Self { id, email: _ } = self;`
            Kind::Let { pattern, .. } | Kind::LetCondition { pattern, .. } => vec![*pattern],
            Kind::Match { arms, .. } => {
                let patterns = arms.iter().map(|&arm| match *tree.kind(arm) {
                    Kind::Arm { pattern, .. } => Some(pattern),
                    _ => None,
                });
                patterns.collect::<Option<_>>()?
            }
            _ => return None,
        };
        found.extend(read_by(project, file, patterns, ty)?);
    }
    found.sort_unstable();
    found.dedup();
    let shown = found.into_iter().map(|(owner, field)| Shown {
        owner,
        field,
        with: None,
    });
    Some(shown.collect())
}

/// The fields that patterns such as `User { id, .. }` and `Fault::Text(text)` give a name, each
/// with the full name of the `User` or `Fault::Text`. `None` if one gives a name to all of it.
fn read_by(
    project: &Project,
    file: &File,
    patterns: Vec<NodeId>,
    ty: &str,
) -> Option<Vec<(String, String)>> {
    let tree = &file.tree;
    let text = |id: NodeId| tree.text(tree.node(id).span);
    let mut names = Vec::new();
    let mut todo = patterns;
    while let Some(pattern) = todo.pop() {
        let (path, parts) = match tree.kind(pattern) {
            Kind::AnyOf { options } => {
                todo.extend(options);
                continue;
            }
            Kind::Borrow { value, .. } => {
                todo.push(*value);
                continue;
            }
            Kind::Pattern {
                path: Some(path),
                parts,
            } => (*path, parts),
            // `Fault::Gone`
            Kind::Path { .. } => continue,
            _ if text(pattern) == "_" => continue,
            _ => return None,
        };
        let names_of_path = file.names.globals(path);
        let is_type = |name: &&String| *name == ty || !project.cases(name).is_empty();
        let owner = match names_of_path.iter().find(is_type) {
            Some(name) => name,
            None if text(path) == "Self" => ty,
            None => return None,
        };
        for (number, &part) in parts.iter().enumerate() {
            let name = match tree.kind(part) {
                Kind::Named { value, .. } if text(*value) == "_" => continue,
                Kind::Named { name, .. } => tree.text(*name).to_owned(),
                _ if text(part) == "_" => continue,
                _ if text(part) == ".." => {
                    // In `Pair(.., last)`, nobody counts from the front.
                    if number + 1 < parts.len() {
                        return None;
                    }
                    continue;
                }
                _ => number.to_string(),
            };
            names.push((owner.to_owned(), name));
        }
    }
    Some(names)
}
