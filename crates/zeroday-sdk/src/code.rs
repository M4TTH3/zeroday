use zeroday_ast::{File, Kind, NodeId, Place, Project, Span, Type};

/// A piece of code, such as a call or a function.
#[derive(Clone, Copy)]
pub struct Code<'a> {
    pub(crate) project: &'a Project,
    pub(crate) place: Place,
}

impl<'a> Code<'a> {
    pub(crate) fn source(self) -> &'a File {
        self.project.file(self.place.file)
    }

    pub(crate) fn span(self) -> Span {
        self.source().tree.node(self.place.node).span
    }

    /// The path of its file, such as `src/main.rs`.
    pub fn file(self) -> &'a str {
        &self.source().path
    }

    /// Its line, counted from 1. For a call in a long chain, this is the line
    /// with the name of the method.
    pub fn line(self) -> usize {
        let tree = &self.source().tree;
        let start = match self.kind() {
            Kind::MethodCall { method, .. } => *method,
            _ => self.span(),
        };
        tree.line(start.start)
    }

    /// How many lines it takes up.
    pub fn line_count(self) -> usize {
        let tree = &self.source().tree;
        let Span { start, end } = self.span();
        tree.line(end.saturating_sub(1).max(start)) - tree.line(start) + 1
    }

    /// The code as it was written.
    pub fn text(self) -> &'a str {
        self.source().tree.text(self.span())
    }

    /// Its name, such as the method in `a.b()` or the name of a function.
    /// Empty if it has none.
    pub fn name(self) -> &'a str {
        let name = self.kind().name();
        name.map_or("", |name| self.source().tree.text(name))
    }

    /// The full names this may refer to, such as `sqlx::query`. Empty for a
    /// variable. There can be several after an import such as `use sqlx::*`.
    pub fn full_names(self) -> &'a [String] {
        let node = match self.kind() {
            Kind::Call { callee, .. } => *callee,
            Kind::Macro { path, .. } | Kind::Attribute { path, .. } => *path,
            Kind::New { ty, .. } => *ty,
            _ => self.place.node,
        };
        self.source().names.globals(node)
    }

    /// What it is. A match on this gives numbers for the parts, which
    /// [`Code::at`] turns into code again.
    pub fn kind(self) -> &'a Kind {
        self.source().tree.kind(self.place.node)
    }

    /// Another piece of code in the same file.
    pub fn at(self, node: NodeId) -> Code<'a> {
        let place = Place { node, ..self.place };
        Code { place, ..self }
    }

    /// The code directly around it.
    pub fn parent(self) -> Option<Code<'a>> {
        let parent = self.source().tree.node(self.place.node).parent?;
        Some(self.at(parent))
    }

    /// The function it is in.
    pub fn function(self) -> Option<Code<'a>> {
        self.around()
            .find(|code| matches!(code.kind(), Kind::Function { .. }))
    }

    /// Everything around it, from the inside out.
    pub fn around(self) -> impl Iterator<Item = Code<'a>> {
        let tree = &self.source().tree;
        tree.around(self.place.node).map(move |id| self.at(id))
    }

    /// This code and everything in it, from top to bottom.
    pub fn inside(self) -> impl Iterator<Item = Code<'a>> {
        let tree = &self.source().tree;
        tree.inside(self.place.node).map(move |id| self.at(id))
    }

    /// The arguments of a call or macro. Empty for anything else.
    pub fn args(self) -> Vec<Code<'a>> {
        match self.kind() {
            Kind::Call { args, .. } | Kind::MethodCall { args, .. } | Kind::Macro { args, .. } => {
                args.iter().map(|&arg| self.at(arg)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The `a` in `a.b()`.
    pub fn receiver(self) -> Option<Code<'a>> {
        match self.kind() {
            Kind::MethodCall { receiver, .. } => Some(self.at(*receiver)),
            _ => None,
        }
    }

    /// Its type, or `None` if nobody wrote it down. Only the compiler knows the
    /// type of something like `db.first()`.
    pub fn type_of(self) -> Option<Type> {
        self.project.type_of(self.place)
    }

    /// Whether it is only compiled for tests.
    pub fn is_test(self) -> bool {
        self.source().is_test(self.place.node)
    }

    /// The tree as one line of text, such as `Field name(Path p)` for `p.name`.
    pub fn outline(self) -> String {
        self.source().tree.outline(self.place.node)
    }

    pub(crate) fn is_named(self, wanted: &str) -> bool {
        let mut names = self.full_names().iter();
        names.any(|name| self.project.name_ends_with(name, wanted))
    }
}

impl std::fmt::Debug for Code<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{} {}", self.file(), self.line(), self.text())
    }
}

/// Calls that lead from one function to another.
#[derive(Clone, Debug)]
pub struct Route<'a> {
    calls: Vec<Code<'a>>,
}

impl<'a> Route<'a> {
    pub(crate) fn new(project: &'a Project, calls: Vec<Place>) -> Self {
        let code = |place| Code { project, place };
        Route {
            calls: calls.into_iter().map(code).collect(),
        }
    }

    /// The first call.
    pub fn first(&self) -> Code<'a> {
        self.calls[0]
    }

    /// Every call, in order.
    pub fn calls(&self) -> &[Code<'a>] {
        &self.calls
    }
}
