//! Which field gets the old value if a macro wrote the `From`, as `thiserror` does for
//! `Load(#[from] io::Error)`.

use super::Search;
use crate::project::{Place, Project};
use crate::ty::Type;
use crate::{Kind, NodeId, std_types};

impl Project {
    /// The field that gets the old value in `x?`, `x.into()`, `Fault::from(x)` and
    /// `map_err(Fault::from)`, if a macro wrote that `from`, as for `Load(#[from] io::Error)`. Has
    /// the full name of the struct or case, and the name or number of the field.
    pub fn field_of_derived_from(&self, at: Place) -> Option<(String, String)> {
        let file = self.file(at.file);
        let search = Search::new(self);
        let on = |node| Place { node, ..at };
        let error = |place| std_types::error_of(&search.value(place)?);
        let owner = |name| {
            let name = self.only_name(file.names.globals(name))?;
            Some(Type::plain(name.strip_suffix("::from")?))
        };
        // Few types have one, and the type of the old value takes longer to find.
        let fields = |to: Option<Type>| {
            let fields = search.fields_with_from(&to?);
            Some(fields).filter(|fields| !fields.is_empty())
        };
        let (fields, from) = match file.tree.kind(at.node) {
            Kind::OrReturn { value } => {
                let to = std_types::error_of(&search.result_around(at)?);
                (fields(to)?, error(on(*value))?)
            }
            Kind::MethodCall { receiver, .. } => {
                let to = search.wanted(at, Vec::new());
                (fields(to)?, search.value(on(*receiver))?)
            }
            Kind::Call { callee, args } => {
                (fields(owner(*callee))?, search.value(on(*args.first()?))?)
            }
            Kind::Path { .. } => {
                let fields = fields(owner(at.node))?;
                match file.tree.kind(file.tree.node(at.node).parent?) {
                    Kind::MethodCall {
                        receiver, method, ..
                    } if file.tree.text(*method) == "map_err" => (fields, error(on(*receiver))?),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let mut fitting: Vec<_> = fields
            .iter()
            .filter(|(_, ty)| ty.name == from.name)
            .collect();
        if fitting.len() > 1 {
            fitting.retain(|(_, ty)| *ty == from);
        }
        match fitting[..] {
            [(field, _)] => Some(field.clone()),
            _ => None,
        }
    }
}

impl Search<'_> {
    /// The fields of a type that a macro of `thiserror` or `derive_more` writes a `from` for, each
    /// with the full name of the struct or case, and its type.
    fn fields_with_from(&self, to: &Type) -> Vec<((String, String), Type)> {
        let mut found = Vec::new();
        for &place in self.project.defined(&to.name) {
            let file = self.project.file(place.file);
            let tree = &file.tree;
            let Kind::TypeDef { parts, .. } = tree.kind(place.node) else {
                continue;
            };
            let derived = tree.derived(place.node).into_iter();
            let mut derived = derived.flat_map(|name| file.names.globals(name));
            let derives_from = derived.any(|name| name == "derive_more::From");
            let is_from = |attribute: NodeId| {
                let name = tree.kind(tree.name_node(attribute)).name();
                name.is_some_and(|name| tree.text(name) == "from")
            };
            let cases = parts.iter().filter_map(|&part| match tree.kind(part) {
                Kind::Variant { name, parts } => {
                    Some((format!("{}::{}", to.name, tree.text(*name)), parts))
                }
                _ => None,
            });
            for (owner, fields) in cases.chain([(to.name.clone(), parts)]) {
                for (number, &field) in fields.iter().enumerate() {
                    let Kind::FieldDef { name, ty } = *tree.kind(field) else {
                        continue;
                    };
                    let is_marked = || tree.attributes(field).into_iter().any(is_from);
                    if !(derives_from && fields.len() == 1 || is_marked()) {
                        continue;
                    }
                    let name = name.map_or(number.to_string(), |name| tree.text(name).to_owned());
                    let ty = self.written(Place { node: ty, ..place });
                    let field = (owner.clone(), name);
                    if let Some(ty) = ty.filter(|_| found.iter().all(|(known, _)| *known != field))
                    {
                        found.push((field, ty));
                    }
                }
            }
        }
        found
    }
}
