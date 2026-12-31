//! What the code of a `macro_rules` is in each call of the macro.

use crate::made::Use;
use crate::ty::Type;
use crate::{Place, Project};

/// A function, type, field or case in a `macro_rules`, as one call of the macro makes it. In a
/// `$( .. )*`, there is one for each turn.
#[derive(Clone, Debug, PartialEq)]
pub struct MacroVersion {
    /// Its full names. There are several if the call is in a file with several modules.
    pub names: Vec<String>,
    by: Use,
}

impl MacroVersion {
    /// The call of the macro. If macros call each other, it is the one outside of all of them.
    pub fn call(&self) -> Place {
        self.by.call
    }
}

impl Project {
    /// Everything that the calls of a macro make of some code in it. Empty for code that is in no
    /// macro, and if nobody can tell what it is called.
    pub fn macro_versions(&self, code: Place) -> Vec<MacroVersion> {
        let mut found: Vec<MacroVersion> = Vec::new();
        for (name, by) in self.made().versions(code) {
            match found.last_mut().filter(|last| last.by == *by) {
                Some(last) => last.names.push(name.clone()),
                None => found.push(MacroVersion {
                    names: vec![name.clone()],
                    by: by.clone(),
                }),
            }
        }
        found
    }

    /// The type of the code in this version, like [`Project::outer_type_of`].
    pub fn type_in_version(&self, code: Place, version: &MacroVersion) -> Option<Type> {
        let owner = version.names.first()?.rsplit_once("::");
        let owner = owner.map_or("", |(owner, _)| owner);
        self.type_with_use(code, Type::plain(owner), version.by.clone())
    }

    /// What a `$x` next to the code is in this version, as it is in the call.
    pub fn given_in_version(&self, input: Place, version: &MacroVersion) -> Option<Place> {
        let tree = &self.file(input.file).tree;
        let name = tree.text(tree.node(input.node).span);
        self.made().value_for(self, input, name, &version.by)?.code
    }

    /// For a type in a call such as `make! { struct User { .. } }`, the one in the macro that this
    /// turns into. Empty for others.
    pub fn made_from(&self, given: Place) -> &[Place] {
        self.made().again(given)
    }

    /// Whether a type in a macro is only there for types that are also in the calls, as with
    /// `make! { struct User { .. } }`.
    pub fn is_made_from_others(&self, ty: Place) -> bool {
        self.made().is_always_given(self, ty)
    }
}
