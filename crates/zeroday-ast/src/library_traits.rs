//! Methods that a library adds to types of others. After `use billing::Run;`, a `sql.run_on(&db)` on
//! a `String` is the `billing::Run::run_on`. Rust only takes that one if the trait is imported, and
//! if the type has no such method itself.

use crate::imported::{imports, modules_at};
use crate::{Kind, NodeId, Place, Project, Type, has_method, is_common, std_methods};

/// How some code gets a trait.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Import {
    /// With a star, as in `use billing::prelude::*`, or only in some builds. Nobody knows if the
    /// trait is in there.
    Maybe,
    /// As in `use billing::Run`.
    Surely,
}

/// A method call, and the trait that somebody asks for.
struct Asked<'a> {
    call: Place,
    value: Place,
    method: &'a str,
    /// Its full name, such as `billing::Run`.
    owner: &'a str,
}

impl Project {
    /// Whether a method call can be one that a trait of a library adds, by the full name of that.
    pub fn can_be_of_trait(&self, call: Place, name: &str) -> bool {
        let Some(asked) = self.asked(call, name) else {
            return false;
        };
        let has_it = |ty: &Type| {
            ty.parameter().is_some()
                || has_method(&ty.name, asked.method)
                || self.calls().has_method(self, &ty.name, asked.method)
                || self.libraries().of_method(&ty.name, asked.method).count() > 0
        };
        self.import_of_trait(&asked).is_some()
            && match self.type_of(asked.value) {
                Some(ty) => !ty.with_target().any(has_it),
                None => !is_common(asked.method),
            }
    }

    /// The same, but only if it cannot be another one. So this is only for types of the standard
    /// library, because we know the methods of those.
    pub fn is_surely_of_trait(&self, call: Place, name: &str) -> bool {
        let asked = self.asked(call, name);
        asked.is_some_and(|asked| {
            let ty = || self.type_of(asked.value);
            self.import_of_trait(&asked) == Some(Import::Surely)
                && ty().is_some_and(|ty| self.can_only_be_added(asked.method, &ty))
        })
    }

    /// The same for a call on a value of this type.
    pub(crate) fn is_surely_of_trait_on(&self, ty: &Type, call: Place, name: &str) -> bool {
        let asked = self.asked(call, name);
        asked.is_some_and(|asked| {
            self.import_of_trait(&asked) == Some(Import::Surely)
                && self.can_only_be_added(asked.method, ty)
        })
    }

    /// Whether only a library can have added this method to a type.
    fn can_only_be_added(&self, method: &str, ty: &Type) -> bool {
        let has_none = |ty: &Type| std_methods::is_known(&ty.name) && !has_method(&ty.name, method);
        ty.is_clear() && ty.with_target().all(has_none) && !self.calls().is_added(method)
    }

    fn asked<'a>(&self, call: Place, name: &'a str) -> Option<Asked<'a>> {
        let (owner, method) = name.rsplit_once("::")?;
        let tree = &self.file(call.file).tree;
        let Kind::MethodCall {
            receiver,
            method: written,
            ..
        } = tree.kind(call.node)
        else {
            return None;
        };
        let last = owner.rsplit("::").next()?;
        // A module has no methods. And for a trait of the project, we can read for what it is.
        let is_it = tree.text(*written) == method
            && last.starts_with(char::is_uppercase)
            && !self.is_own(name);
        is_it.then_some(Asked {
            call,
            value: Place {
                node: *receiver,
                ..call
            },
            method,
            owner,
        })
    }

    /// The best import of a trait that this code can use.
    fn import_of_trait(&self, asked: &Asked) -> Option<Import> {
        let file = self.file(asked.call.file);
        let tree = &file.tree;
        let package = asked.owner.split("::").next();
        let is_around = |import: NodeId| {
            // One in a function is only for the code in there.
            let block = tree
                .around(import)
                .find(|&id| matches!(tree.kind(id), Kind::Block { .. } | Kind::Module { .. }));
            let is_there = match block {
                Some(block) => tree.around(asked.call.node).any(|id| id == block),
                None => true,
            };
            is_there && modules_at(file, import).eq(modules_at(file, asked.call.node))
        };
        let found = imports(file).filter_map(|import| {
            let Kind::Import { star, .. } = tree.kind(import) else {
                return None;
            };
            let names = file.names.globals(import);
            let is_from_there = |name: &String| name.split("::").next() == package;
            let is_it = match star {
                true => names.iter().any(is_from_there),
                false => names.iter().any(|name| name == asked.owner),
            };
            if !is_it || !is_around(import) {
                return None;
            }
            let is_always_there = || {
                let mut nodes = std::iter::once(import).chain(tree.around(import));
                !nodes.any(|id| tree.is_conditional(id))
            };
            Some(match !star && names.len() == 1 && is_always_there() {
                true => Import::Surely,
                false => Import::Maybe,
            })
        });
        found.max()
    }
}
