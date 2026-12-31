//! What belongs to some code: its fields, inputs, value and body, and what its names stand for.

use zeroday_ast::{Certainty, Kind, NodeId, Place, Span, VariableId};

use crate::Code;
use crate::maximums::changes_of;

impl<'a> Code<'a> {
    /// The fields of a struct or variant, the variants of an enum, and what is in a tuple or an array
    /// such as `(1, x)`. Empty for other code. For the inputs of a call, also of a macro such as
    /// `vec![1, x]`, use [`Code::args`].
    pub fn parts(self) -> Vec<Code<'a>> {
        match self.kind() {
            Kind::TypeDef { parts: all, .. }
            | Kind::Variant { parts: all, .. }
            | Kind::List { items: all } => self.all(all),
            _ => Vec::new(),
        }
    }

    /// The inputs of a function or closure, also `self`. Each is a [`Kind::Param`].
    pub fn params(self) -> Vec<Code<'a>> {
        match self.kind() {
            Kind::Function { params, .. } | Kind::Closure { params, .. } => self.all(params),
            _ => Vec::new(),
        }
    }

    /// The type after the `->` of a function or closure.
    pub fn result(self) -> Option<Code<'a>> {
        match self.kind() {
            Kind::Function { result, .. } | Kind::Closure { result, .. } => {
                result.map(|result| self.at(result))
            }
            _ => None,
        }
    }

    /// The code in a function, closure or loop. `None` if there is none, as for a method of a
    /// trait that has to be written for each type.
    pub fn body(self) -> Option<Code<'a>> {
        match self.kind() {
            Kind::Function { body, .. } => body.map(|body| self.at(body)),
            Kind::Closure { body, .. }
            | Kind::Async { body }
            | Kind::Loop { body, .. }
            | Kind::While { body, .. }
            | Kind::For { body, .. }
            | Kind::Arm { body, .. } => Some(self.at(*body)),
            _ => None,
        }
    }

    /// The trait of an `impl`, such as `Job` for `impl Job for Mail`. `None` for an `impl Mail`.
    /// [`Code::self_type`] gives the `Mail`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind};
    ///
    /// /// The trait that a method is from, if the type has it from one.
    /// fn trait_of(method: Code) -> Option<Code> {
    ///     let mut around = method.around();
    ///     around.find(|code| matches!(code.kind(), Kind::Impl { .. }))?.interface()
    /// }
    /// ```
    pub fn interface(self) -> Option<Code<'a>> {
        match self.kind() {
            Kind::Impl { interface, .. } => interface.map(|interface| self.at(interface)),
            _ => None,
        }
    }

    /// What is on the right side of a `let`, a constant or an assignment, or after the name in
    /// `Point { x: 1 }` and `#[path = "a.rs"]`.
    pub fn value(self) -> Option<Code<'a>> {
        match self.kind() {
            Kind::Let { value, .. } | Kind::Global { value, .. } => {
                value.map(|value| self.at(value))
            }
            Kind::LetCondition { value, .. }
            | Kind::Assign { value, .. }
            | Kind::Named { value, .. } => Some(self.at(*value)),
            _ => None,
        }
    }

    /// The `x` in `&x.clone()? as u64`. This is [`Code::unwrapped`], and it also leaves out every
    /// `as`. A number can be another one after that, as in `300 as u8`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `load(id as u32)`, where nothing else happens to the `id`.
    /// fn loads<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut loads = cx.calls("crate::load");
    ///     let is_id = |arg: Code| arg.without_casts().name() == "id";
    ///     loads.retain(|load| load.arg(0).is_some_and(is_id));
    ///     loads
    /// }
    /// ```
    pub fn without_casts(self) -> Code<'a> {
        let mut code = self.unwrapped();
        while let Kind::Cast { value, .. } = *code.kind() {
            code = code.at(value).unwrapped();
        }
        code
    }

    /// One step closer to the start of some code, as from `header.count` to `header`.
    pub(crate) fn towards_start(self) -> Option<Code<'a>> {
        let next = match *self.kind() {
            Kind::Field { of, .. } | Kind::Index { of, .. } => of,
            Kind::MethodCall { receiver, .. } => receiver,
            Kind::Await { value } | Kind::Borrow { value, .. } | Kind::OrReturn { value } => value,
            Kind::Unary { op, value } if self.text_of(op) == "*" => value,
            _ => return None,
        };
        Some(self.at(next))
    }

    /// Whether this is an input such as `a: &mut String` or `&mut self`.
    pub(crate) fn is_mutable_input(self) -> bool {
        matches!(self.kind(), Kind::Param { mutable: true, .. })
    }

    /// Whether a function gives something like `&mut User` or `Option<&mut User>`.
    pub(crate) fn returns_mutable(self) -> bool {
        let Some(result) = self.result() else {
            return false;
        };
        let last = self.params().last().map(|last| last.span().end);
        // The tree only has the `User` of a `&mut User`, so this has the text before it too.
        let text = self.text_of(Span {
            start: last.unwrap_or(self.span().start),
            end: result.span().end,
        });
        text.contains("mut ")
    }

    /// Whether everything fits to this part of a pattern. That is so for `_`, `..`, `()`, a name,
    /// and the `id: _` in `Login { id: _ }`.
    pub(crate) fn fits_always(self) -> bool {
        let mut pattern = self;
        while let Kind::Named { value, .. } = *pattern.kind() {
            pattern = pattern.at(value);
        }
        match pattern.kind() {
            // `[]` has no parts either.
            Kind::Pattern { path: None, parts } => {
                parts.is_empty() && !pattern.text().starts_with('[')
            }
            Kind::Binding { inner: None, .. } => true,
            _ => false,
        }
    }

    /// Whether a pattern is for a good answer such as `Ok(x)`, or for a bad one such as `Err(x)`.
    /// A `Reply::Err` counts too, but a `Level::None` is no error.
    pub(crate) fn is_for_good(self) -> Option<bool> {
        match self.variant().name() {
            "Ok" => Some(true),
            "Err" => Some(false),
            "Some" if self.is_of_usual_enum() => Some(true),
            "None" if self.is_of_usual_enum() => Some(false),
            _ => None,
        }
    }

    /// Whether an `Ok(x)` or `None` is the one of a `Result` or an `Option`. An enum of your own can
    /// have more than a good and a bad answer.
    pub(crate) fn is_of_usual_enum(self) -> bool {
        !zeroday_ast::is_of_other_enum(self.source(), self.variant().place.node)
    }

    /// The `Ok` in `Ok(x)`.
    pub(crate) fn variant(self) -> Code<'a> {
        match *self.kind() {
            Kind::Pattern {
                path: Some(path), ..
            }
            | Kind::Call { callee: path, .. } => self.at(path),
            _ => self,
        }
    }

    /// What the name in this code stands for in this project, such as the struct for a type, the
    /// variant for `State::Open`, or the function for a call. For a macro such as `fail!(x)`, that is
    /// its `macro_rules`. For a function that such a macro makes, it is the one in there. For
    /// `store.save()` with a `store: &dyn Store`, it is the `save` in the trait. There can
    /// be several, for example one for each system, but only what can be
    /// [in one build](Code::is_built_with) with this code. Empty for a library, and for code
    /// without a name.
    ///
    /// [`ProjectCx::definitions_of`](crate::ProjectCx::definitions_of) does this for a name that
    /// you know, and [`ProjectCx::definitions_of_type`](crate::ProjectCx::definitions_of_type)
    /// for a type.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// The structs and enums of ours that a field has in it, also in `Option<Vec<User>>`.
    /// fn types_in(field: Code) -> Vec<Code> {
    ///     field.inside().flat_map(Code::definitions).collect()
    /// }
    /// ```
    ///
    /// For a `type Users = Vec<User>`, that is the `type` and not the `User`. The parts of
    /// [`Code::type_of`] go through such a name.
    pub fn definitions(self) -> Vec<Code<'a>> {
        let project = self.project();
        let name = match self.kind() {
            Kind::Macro { path, .. } => {
                let all = project.macro_definitions(self.at(*path).place).into_iter();
                return all.map(|place| Code { place, ..self }).collect();
            }
            Kind::Path { .. } | Kind::NamedType { .. } => self,
            Kind::Call { .. } | Kind::New { .. } => {
                self.at(self.source().tree.name_node(self.place.node))
            }
            Kind::MethodCall { .. } => {
                let mut found = self.sure_targets();
                if let Some((declared, Certainty::Sure)) =
                    self.declarations().filter(|_| found.is_empty())
                {
                    found.extend(declared.into_iter().map(|place| Code { place, ..self }));
                }
                return found;
            }
            _ => return Vec::new(),
        };
        let mut found: Vec<Place> = Vec::new();
        for name in name.full_names() {
            found.extend(project.defined(&name).iter().chain(project.cases(&name)));
        }
        // `Post` can have the function in `Post::read(1)` from a trait, or a macro made it.
        if found.is_empty() && matches!(self.kind(), Kind::Call { .. } | Kind::Path { .. }) {
            return self.sure_targets();
        }
        found.sort_unstable();
        found.dedup();
        let found = found.into_iter().map(|place| Code { place, ..self });
        found
            .filter(|code| project.can_mean(self.place, code.place))
            .collect()
    }

    /// All code that says how to use a definition, from top to bottom. For a function, that is
    /// everything but its attributes and its body, so it has the inputs, the result, and what is
    /// in `<..>` and `where`. For a type, private fields are left out too.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// Functions that show others which database we use.
    /// fn shows_sqlx<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.functions();
    ///     all.retain(|function| function.signature().iter().any(|ty| ty.is_from("sqlx")));
    ///     all
    /// }
    /// ```
    pub fn signature(self) -> Vec<Code<'a>> {
        let nodes = self.source().tree.declaration(self.place.node);
        nodes.into_iter().map(|node| self.at(node)).collect()
    }

    /// Every place that uses the variables which this code creates, from top to bottom. It can
    /// be a `let`, an input, a pattern, or one of the uses. Empty for other code. This is the
    /// other way around from [`Code::created_by`].
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Inputs that a function never looks at.
    /// fn unused<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let inputs = cx.functions().into_iter().flat_map(Code::params);
    ///     inputs.filter(|input| input.variable_uses().is_empty()).collect()
    /// }
    /// ```
    pub fn variable_uses(self) -> Vec<Code<'a>> {
        let file = self.source();
        let variables = self.variables().into_iter();
        let uses = variables.flat_map(|variable| file.names.uses_of(variable));
        let mut uses: Vec<Code> = uses.map(|&node| self.at(node)).collect();
        uses.retain(|code| matches!(code.kind(), Kind::Path { .. }));
        uses.sort_by_key(|code| (code.span().start, code.place.node));
        uses.dedup();
        uses
    }

    /// Every place in the function that can change the variables which this code creates, from top
    /// to bottom. Ask the same code as for [`Code::variable_uses`]. These count:
    ///
    /// - `x = 1`, `x += 1`, `x.name = name` and `x[0] = 1`
    /// - every `&mut x`, as in `fill(&mut x)`
    /// - methods that write into it, such as `x.push(1)` and `x[4..].copy_from_slice(data)`. For
    ///   one of a library, we go by its name and by whether somebody uses what it gives.
    ///
    /// The `let` itself does not count. What another thread or a [`Cell`](std::cell::Cell)
    /// changes is not in the list.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind};
    ///
    /// /// Everything that a variable is set to, as the `true` in `let mut ok = false; ok = true;`.
    /// fn values(variable: Code) -> Vec<Code> {
    ///     let changes = variable.variable_changes().into_iter();
    ///     let later = changes.filter_map(|change| match *change.kind() {
    ///         Kind::Assign { value, .. } => Some(change.at(value)),
    ///         _ => None,
    ///     });
    ///     variable.made_from().into_iter().chain(later).collect()
    /// }
    /// ```
    pub fn variable_changes(self) -> Vec<Code<'a>> {
        let names = &self.source().names;
        let variables = self.variables().into_iter();
        let created = variables.map(|variable| self.at(names.created_at(variable)));
        let mut found = changes_of(&created.collect::<Vec<_>>());
        found.sort_by_key(|code| (code.span().start, code.place.node));
        found.dedup();
        found
    }

    /// The variables that this code creates, or the one that it uses.
    pub(crate) fn variables(self) -> Vec<VariableId> {
        let is_new = |code: &Code| matches!(code.kind(), Kind::Binding { .. });
        let created: Vec<Code> = match self.kind() {
            Kind::Path { .. } => vec![self],
            _ => self.pattern().inside().filter(is_new).collect(),
        };
        let names = &self.source().names;
        let created = created.into_iter();
        let variables = created.filter_map(|code| names.variable(code.place.node));
        variables.collect()
    }

    /// Whether some other code is in this one, or is the same.
    pub fn contains(self, other: Code) -> bool {
        self.place.file == other.place.file
            && std::iter::once(other.place.node)
                .chain(other.source().tree.around(other.place.node))
                .any(|node| node == self.place.node)
    }

    /// The part of a `let`, input, loop or arm that creates variables.
    pub(crate) fn pattern(self) -> Code<'a> {
        match self.kind() {
            Kind::Let { pattern, .. }
            | Kind::Param { pattern, .. }
            | Kind::For { pattern, .. }
            | Kind::Arm { pattern, .. }
            | Kind::LetCondition { pattern, .. } => self.at(*pattern),
            _ => self,
        }
    }

    fn all(self, nodes: &[NodeId]) -> Vec<Code<'a>> {
        nodes.iter().map(|&node| self.at(node)).collect()
    }
}
