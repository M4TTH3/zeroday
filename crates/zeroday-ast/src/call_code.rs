//! What a piece of code calls, as it is written there.

use crate::{Kind, NodeId, Tree};

/// A call of a function, a method or a macro.
///
/// This is only what is written. [`Calls`](crate::Calls) knows which function that is.
#[derive(Clone, Copy, Debug)]
pub struct CallCode<'a> {
    /// What is called.
    pub what: Callable,
    /// The last part of its name, such as `find` in `db::find(id)`. Empty if there is none, as in
    /// `all[0](id)`. [`Tree::name_node`] has the whole name.
    pub name: &'a str,
    /// The `x` in `x.f(a)`.
    pub receiver: Option<NodeId>,
    /// The `a` in `f(a)` and in `x.f(a)`.
    pub args: &'a [NodeId],
    /// The `A` in `x.f::<A>()`. Those of a function are a part of its name.
    pub types: &'a [NodeId],
}

/// What a [`CallCode`] calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callable {
    /// A function, or a variable with one in it.
    Function,
    /// A method of a value.
    Method,
    /// A macro.
    Macro,
}

impl CallCode<'_> {
    /// Whether this is `x.f(a)`.
    pub fn is_method(&self) -> bool {
        self.what == Callable::Method
    }

    /// Whether this is `f(a)`.
    pub fn is_function(&self) -> bool {
        self.what == Callable::Function
    }

    /// Whether this is `f!(a)`.
    pub fn is_macro(&self) -> bool {
        self.what == Callable::Macro
    }
}

impl Tree {
    /// What some code calls. `None` if it is no call.
    pub fn call(&self, code: NodeId) -> Option<CallCode<'_>> {
        let (what, receiver, args, types) = match self.kind(code) {
            Kind::Call { args, .. } => (Callable::Function, None, args, &[][..]),
            Kind::Macro { args, .. } => (Callable::Macro, None, args, &[][..]),
            Kind::MethodCall {
                receiver,
                args,
                types,
                ..
            } => (Callable::Method, Some(*receiver), args, &types[..]),
            _ => return None,
        };
        Some(CallCode {
            what,
            name: self.last_name(code).unwrap_or_default(),
            receiver,
            args,
            types,
        })
    }

    /// Whether some code is only a name, such as `user` or `db::find`.
    pub fn is_name(&self, code: NodeId) -> bool {
        matches!(self.kind(code), Kind::Path { .. })
    }

    /// The last name in some code, such as `find` in `db::find(id)` and in `list.find(id)`.
    pub fn last_name(&self, code: NodeId) -> Option<&str> {
        let name = self.kind(self.name_node(code)).name()?;
        Some(self.text(name))
    }
}
