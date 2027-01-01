use crate::{NodeId, Span};

/// What a piece of code is.
///
/// Every language is translated into these, so a rule works on all of them.
///
/// `Code::at` turns a [`NodeId`] into code, and `Code::text_of` turns a [`Span`],
/// such as a name or sign, into text. Words such as `pub` and `async` are not in
/// here, see `Code::is_public` and the like.
// Before adding a kind, check that it also means something in Python and
// JavaScript. If it does not, leave it as `Other`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[allow(missing_docs, reason = "the examples explain most of them")]
pub enum Kind {
    // Definitions
    /// A whole file.
    File {
        items: Vec<NodeId>,
    },
    /// `mod a { ... }`, or `mod a;` when the items are in another file.
    Module {
        name: Span,
        items: Option<Vec<NodeId>>,
    },
    /// `use a::b as c`. A list such as `use a::{b, c}` becomes one import each.
    Import {
        path: Vec<Span>,
        alias: Option<Span>,
        star: bool,
    },
    /// A function or method. There is no body if it is only declared.
    Function {
        name: Span,
        params: Vec<NodeId>,
        result: Option<NodeId>,
        body: Option<NodeId>,
    },
    /// One parameter of a function or closure, also `self`. With `mutable` the
    /// function can change a value of its caller, as in `list: &mut Vec<u8>`.
    Param {
        pattern: NodeId,
        ty: Option<NodeId>,
        mutable: bool,
    },
    /// A struct, enum or class. The parts of an enum are `Variant`, and those
    /// of the others `FieldDef`.
    TypeDef {
        name: Span,
        parts: Vec<NodeId>,
    },
    /// A field of a type. It has no name in `struct Id(u64)`.
    FieldDef {
        name: Option<Span>,
        ty: NodeId,
    },
    /// One case of an enum.
    Variant {
        name: Span,
        parts: Vec<NodeId>,
    },
    /// `type Name = Other`
    TypeAlias {
        name: Span,
        ty: NodeId,
    },
    /// A trait or interface.
    Interface {
        name: Span,
        items: Vec<NodeId>,
    },
    /// The methods of a type, such as `impl Show for Cache { ... }`.
    Impl {
        target: NodeId,
        interface: Option<NodeId>,
        items: Vec<NodeId>,
    },
    /// A constant or a global variable.
    Global {
        name: Span,
        mutable: bool,
        ty: Option<NodeId>,
        value: Option<NodeId>,
    },
    /// `#[route("/")]` in Rust, or a decorator. It is a child of what it is
    /// written above.
    Attribute {
        path: NodeId,
        args: Vec<NodeId>,
    },

    // Statements
    /// `{ a; b }`. The value is the last line, if it is the result of the block.
    Block {
        label: Option<Span>,
        body: Vec<NodeId>,
        value: Option<NodeId>,
    },
    /// Creates variables. `otherwise` is the block after `else`.
    Let {
        pattern: NodeId,
        ty: Option<NodeId>,
        value: Option<NodeId>,
        otherwise: Option<NodeId>,
    },
    /// Changes a variable. The operator is set for `+=` and the like.
    Assign {
        target: NodeId,
        op: Option<Span>,
        value: NodeId,
    },
    If {
        condition: NodeId,
        then: NodeId,
        otherwise: Option<NodeId>,
    },
    /// `let Some(x) = y` used as a condition.
    LetCondition {
        pattern: NodeId,
        value: NodeId,
    },
    /// Runs until something leaves it.
    Loop {
        label: Option<Span>,
        body: NodeId,
    },
    While {
        label: Option<Span>,
        condition: NodeId,
        body: NodeId,
    },
    For {
        label: Option<Span>,
        pattern: NodeId,
        over: NodeId,
        body: NodeId,
    },
    Match {
        on: NodeId,
        arms: Vec<NodeId>,
    },
    Arm {
        pattern: NodeId,
        guard: Option<NodeId>,
        body: NodeId,
    },
    Return {
        value: Option<NodeId>,
    },
    Break {
        label: Option<Span>,
        value: Option<NodeId>,
    },
    Continue {
        label: Option<Span>,
    },

    // Expressions
    /// A variable or a longer name such as `sqlx::query`. In `::sqlx::query` the
    /// first part is empty.
    Path {
        segments: Vec<Span>,
        types: Vec<NodeId>,
    },
    Literal(Literal),
    Call {
        callee: NodeId,
        args: Vec<NodeId>,
    },
    MethodCall {
        receiver: NodeId,
        method: Span,
        types: Vec<NodeId>,
        args: Vec<NodeId>,
    },
    /// `format!(...)`. Names inside the text, such as `{name}`, are arguments too.
    Macro {
        path: NodeId,
        args: Vec<NodeId>,
    },
    /// A value with a name, as in `Point { x: 1 }` or `println!("{x}", x = 1)`.
    Named {
        name: Span,
        value: NodeId,
    },
    /// `Point { x: 1, ..base }`
    New {
        ty: NodeId,
        fields: Vec<NodeId>,
        base: Option<NodeId>,
    },
    Field {
        of: NodeId,
        name: Span,
    },
    Index {
        of: NodeId,
        index: NodeId,
    },
    /// `[a, b]` or `(a, b)`
    List {
        items: Vec<NodeId>,
    },
    /// `[item; count]`, also as what is in a `vec![item; count]`.
    Repeat {
        item: NodeId,
        count: NodeId,
    },
    Unary {
        op: Span,
        value: NodeId,
    },
    Binary {
        op: Span,
        left: NodeId,
        right: NodeId,
    },
    /// `&x` or `&mut x`
    Borrow {
        mutable: bool,
        value: NodeId,
    },
    /// `x as u64`
    Cast {
        value: NodeId,
        ty: NodeId,
    },
    /// `x?`, which leaves the function if `x` is an error.
    OrReturn {
        value: NodeId,
    },
    Await {
        value: NodeId,
    },
    Closure {
        params: Vec<NodeId>,
        result: Option<NodeId>,
        body: NodeId,
    },
    /// `async { ... }`
    Async {
        body: NodeId,
    },

    // Patterns
    /// Creates a variable. `mutable` is set if it can get another value later, as for `mut name`,
    /// and `inner` for `name @ pattern`.
    Binding {
        name: Span,
        mutable: bool,
        inner: Option<NodeId>,
    },
    /// Takes a value apart, such as `(a, b)` or `Some(x)`.
    Pattern {
        path: Option<NodeId>,
        parts: Vec<NodeId>,
    },
    /// `A | B`
    AnyOf {
        options: Vec<NodeId>,
    },

    // Types
    /// A type with a name, such as `Vec<u8>`. References are left out, so
    /// `&str` is `str`.
    NamedType {
        segments: Vec<Span>,
        types: Vec<NodeId>,
    },

    /// Anything else. What is in it is still translated.
    ///
    /// These names will stay the same: `unsafe`, `range`, `extern`, `impl` and
    /// `dyn` for types such as `dyn Show`, `bounded_type` for `Clone + Show`, and
    /// `macro_rules`. The others come from the parser and may change.
    ///
    /// `..200` and `200..` both have one child. `Code::range_ends` tells which end it is.
    Other {
        name: &'static str,
        children: Vec<NodeId>,
    },
}

/// A value written in the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs, reason = "the names say it all")]
pub enum Literal {
    Text,
    Number,
    Bool,
    Char,
}

impl Kind {
    /// Calls `visit` with every direct child, in the order they are written.
    pub fn each_child(&self, visit: &mut dyn FnMut(NodeId)) {
        let mut all =
            |lists: &[&[NodeId]]| lists.iter().copied().flatten().for_each(|&id| visit(id));
        match self {
            Kind::File { items } | Kind::Interface { items, .. } | Kind::List { items } => {
                all(&[items]);
            }
            Kind::Repeat { item, count } => all(&[&[*item, *count]]),
            Kind::Module { items, .. } => all(&[items.as_deref().unwrap_or_default()]),
            Kind::Import { .. } | Kind::Literal(_) | Kind::Continue { .. } => {}
            Kind::Function {
                params,
                result,
                body,
                ..
            } => all(&[params, result.as_slice(), body.as_slice()]),
            Kind::Param { pattern, ty, .. } => all(&[&[*pattern], ty.as_slice()]),
            Kind::TypeDef { parts, .. } | Kind::Variant { parts, .. } => all(&[parts]),
            Kind::FieldDef { ty, .. } | Kind::TypeAlias { ty, .. } => all(&[&[*ty]]),
            Kind::Impl {
                target,
                interface,
                items,
            } => all(&[interface.as_slice(), &[*target], items]),
            Kind::Global { ty, value, .. } => all(&[ty.as_slice(), value.as_slice()]),
            Kind::Attribute { path, args } | Kind::Macro { path, args } => all(&[&[*path], args]),
            Kind::Block { body, value, .. } => all(&[body, value.as_slice()]),
            Kind::Let {
                pattern,
                ty,
                value,
                otherwise,
            } => all(&[
                &[*pattern],
                ty.as_slice(),
                value.as_slice(),
                otherwise.as_slice(),
            ]),
            Kind::Assign { target, value, .. } => all(&[&[*target, *value]]),
            Kind::If {
                condition,
                then,
                otherwise,
            } => all(&[&[*condition, *then], otherwise.as_slice()]),
            Kind::LetCondition { pattern, value } => all(&[&[*pattern, *value]]),
            Kind::Loop { body, .. } | Kind::Async { body } => all(&[&[*body]]),
            Kind::While {
                condition, body, ..
            } => all(&[&[*condition, *body]]),
            Kind::For {
                pattern,
                over,
                body,
                ..
            } => all(&[&[*pattern, *over, *body]]),
            Kind::Match { on, arms } => all(&[&[*on], arms]),
            Kind::Arm {
                pattern,
                guard,
                body,
            } => all(&[&[*pattern], guard.as_slice(), &[*body]]),
            Kind::Return { value } | Kind::Break { value, .. } => all(&[value.as_slice()]),
            Kind::Path { types, .. } | Kind::NamedType { types, .. } => all(&[types]),
            Kind::Call { callee, args } => all(&[&[*callee], args]),
            Kind::MethodCall {
                receiver,
                types,
                args,
                ..
            } => all(&[&[*receiver], types, args]),
            Kind::New { ty, fields, base } => all(&[&[*ty], fields, base.as_slice()]),
            Kind::Named { value, .. }
            | Kind::Field { of: value, .. }
            | Kind::Unary { value, .. }
            | Kind::Borrow { value, .. }
            | Kind::OrReturn { value }
            | Kind::Await { value } => all(&[&[*value]]),
            Kind::Index { of, index } => all(&[&[*of, *index]]),
            Kind::Binary { left, right, .. } => all(&[&[*left, *right]]),
            Kind::Cast { value, ty } => all(&[&[*value, *ty]]),
            Kind::Closure {
                params,
                result,
                body,
            } => all(&[params, result.as_slice(), &[*body]]),
            Kind::Binding { inner, .. } => all(&[inner.as_slice()]),
            Kind::Pattern { path, parts } => all(&[path.as_slice(), parts]),
            Kind::AnyOf { options } => all(&[options]),
            Kind::Other { children, .. } => all(&[children]),
        }
    }

    /// The name this code has or uses, such as the method in `a.b()`.
    /// For a path it is the last part.
    pub fn name(&self) -> Option<Span> {
        match self {
            Kind::Module { name, .. }
            | Kind::Function { name, .. }
            | Kind::TypeDef { name, .. }
            | Kind::Variant { name, .. }
            | Kind::TypeAlias { name, .. }
            | Kind::Interface { name, .. }
            | Kind::Global { name, .. }
            | Kind::Named { name, .. }
            | Kind::Field { name, .. }
            | Kind::Binding { name, .. }
            | Kind::MethodCall { method: name, .. } => Some(*name),
            Kind::FieldDef { name, .. } => *name,
            Kind::Path { segments, .. } | Kind::NamedType { segments, .. } => {
                segments.last().copied()
            }
            Kind::Import { path, alias, .. } => alias.or(path.last().copied()),
            _ => None,
        }
    }
}
