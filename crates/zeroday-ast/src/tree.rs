use crate::Kind;

/// The number of a node in its [`Tree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

/// A piece of a file, from one byte up to another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    /// The first byte.
    pub start: u32,
    /// The byte after the last one.
    pub end: u32,
}

impl Span {
    /// Whether another span lies fully inside this one.
    pub fn contains(self, other: Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

/// One piece of code.
#[derive(Debug)]
pub struct Node {
    /// What it is.
    pub kind: Kind,
    /// Where it is.
    pub span: Span,
    /// The node around it. Only the whole file has none.
    pub parent: Option<NodeId>,
    /// Children that `kind` has no place for, such as attributes.
    pub extra: Vec<NodeId>,
}

/// A part of the file that could not be fully read.
#[derive(Clone, Debug, PartialEq)]
pub struct Unread {
    /// Where it is.
    pub span: Span,
    /// What went wrong.
    pub why: Why,
}

/// Why a part of the file could not be fully read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// The code is broken.
    Syntax,
    /// The macro with this name has a grammar of its own.
    Macro(Span),
    /// The code is nested too deeply.
    TooDeep,
    /// Reading the file took too long.
    TooSlow,
    /// The code loads more code from a file that is not a `.rs` file.
    OtherFile,
}

/// Longer signatures are cut off.
const MAX_SIGNATURE: usize = 4000;

/// One file as a tree.
///
/// All nodes are in one list and point at each other by number. That makes it
/// easy to go from a node to its parent, and keeps them together in memory.
#[derive(Debug)]
pub struct Tree {
    text: String,
    nodes: Vec<Node>,
    root: NodeId,
    line_starts: Vec<u32>,
    tokens: Vec<Span>,
    bodies: Vec<Span>,
    tests: Vec<Span>,
    unread: Vec<Unread>,
}

impl Tree {
    /// The text of the whole file.
    pub fn source(&self) -> &str {
        &self.text
    }

    /// The node for the whole file.
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// One node.
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    /// The kind of a node.
    pub fn kind(&self, id: NodeId) -> &Kind {
        &self.node(id).kind
    }

    /// The text of a span.
    pub fn text(&self, span: Span) -> &str {
        &self.text[span.start as usize..span.end as usize]
    }

    /// Every node, from top to bottom.
    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.inside(self.root)
    }

    /// A node and everything in it, from top to bottom.
    pub fn inside(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut todo = vec![id];
        std::iter::from_fn(move || {
            let next = todo.pop()?;
            let first = todo.len();
            self.each_child(next, &mut |child| todo.push(child));
            todo[first..].reverse();
            Some(next)
        })
    }

    /// Calls `visit` with every direct child.
    pub fn each_child(&self, id: NodeId, visit: &mut dyn FnMut(NodeId)) {
        let node = self.node(id);
        node.extra.iter().for_each(|&child| visit(child));
        node.kind.each_child(visit);
    }

    /// The nodes around this one, from the inside out.
    pub fn around(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.node(id).parent, |&id| self.node(id).parent)
    }

    /// Whether this is exactly `self`.
    pub fn is_self(&self, id: NodeId) -> bool {
        match self.kind(id) {
            Kind::Path { segments, .. } => {
                matches!(segments[..], [name] if self.text(name) == "self")
            }
            _ => false,
        }
    }

    /// Whether the name of a node is `self`.
    pub(crate) fn is_self_name(&self, id: NodeId) -> bool {
        let name = self.kind(id).name();
        name.is_some_and(|name| self.text(name) == "self")
    }

    /// The line a byte is on, counted from 1.
    pub fn line(&self, byte: u32) -> usize {
        self.line_starts.partition_point(|&start| start <= byte)
    }

    /// The code in a form that stays the same when only its formatting, its
    /// comments or the inside of a body changes. Used to recognise a finding.
    pub fn signature(&self, span: Span) -> String {
        let mut result = String::new();
        let first = self.tokens.partition_point(|t| t.start < span.start);
        let mut skip_to = 0;
        for &token in self.tokens[first..]
            .iter()
            .take_while(|t| t.end <= span.end)
        {
            if token.start < skip_to {
                continue;
            }
            if let Ok(body) = self.bodies.binary_search_by_key(&token.start, |b| b.start) {
                skip_to = self.bodies[body].end;
                continue;
            }
            let text = self.text(token);
            // A comma before a closing bracket comes and goes with line breaks.
            if matches!(text, ")" | "]" | "}" | ">") && result.ends_with(" ,") {
                result.truncate(result.len() - 2);
            }
            if !result.is_empty() {
                result.push(' ');
            }
            let room = MAX_SIGNATURE.saturating_sub(result.len());
            if let Some((end, _)) = text.char_indices().nth(room) {
                result.push_str(&text[..end]);
                break;
            }
            result.push_str(text);
        }
        result
    }

    /// The tree as one line of text, such as `Field name(Path p)` for `p.name`.
    /// Handy to see what a rule has to look for.
    pub fn outline(&self, id: NodeId) -> String {
        let node = self.node(id);
        let mut text = match &node.kind {
            Kind::Other { name, .. } => (*name).to_owned(),
            Kind::Literal(_) => self.text(node.span).to_owned(),
            kind => {
                let debug = format!("{kind:?}");
                let end = debug.find(|c: char| !c.is_alphanumeric());
                debug[..end.unwrap_or(debug.len())].to_owned()
            }
        };
        let names: Vec<&str> = match &node.kind {
            Kind::Path { segments, .. }
            | Kind::NamedType { segments, .. }
            | Kind::Import { path: segments, .. } => {
                segments.iter().map(|&name| self.text(name)).collect()
            }
            kind => kind
                .name()
                .map(|name| self.text(name))
                .into_iter()
                .collect(),
        };
        if !names.is_empty() {
            text = format!("{text} {}", names.join("::"));
        }
        let mut children = Vec::new();
        self.each_child(id, &mut |child| children.push(self.outline(child)));
        match children.is_empty() {
            true => text,
            false => format!("{text}({})", children.join(", ")),
        }
    }

    /// Whether this is only compiled for tests.
    pub fn is_test(&self, id: NodeId) -> bool {
        self.is_test_at(self.node(id).span)
    }

    /// The same for a piece of the text.
    pub fn is_test_at(&self, span: Span) -> bool {
        self.tests.iter().any(|test| test.contains(span))
    }

    /// The parts that could not be fully read.
    pub fn unread(&self) -> &[Unread] {
        &self.unread
    }
}

/// Builds a [`Tree`] from the inside out, so children are added before parents.
#[derive(Default)]
pub struct TreeBuilder {
    nodes: Vec<Node>,
    tokens: Vec<Span>,
    bodies: Vec<Span>,
    tests: Vec<Span>,
    unread: Vec<Unread>,
}

impl TreeBuilder {
    /// Adds a node and becomes the parent of its children.
    pub fn add(&mut self, kind: Kind, span: Span) -> NodeId {
        let id = NodeId(u32::try_from(self.nodes.len()).expect("files are far smaller"));
        kind.each_child(&mut |child| self.nodes[child.0 as usize].parent = Some(id));
        self.nodes.push(Node {
            kind,
            span,
            parent: None,
            extra: Vec::new(),
        });
        id
    }

    /// Adds children that the node's kind has no place for.
    pub fn attach(&mut self, id: NodeId, extra: Vec<NodeId>) {
        for &child in &extra {
            self.nodes[child.0 as usize].parent = Some(id);
        }
        self.nodes[id.0 as usize].extra.extend(extra);
    }

    /// The kind of a node that was already added.
    pub fn kind(&self, id: NodeId) -> &Kind {
        &self.nodes[id.0 as usize].kind
    }

    /// The span of a node that was already added.
    pub fn span(&self, id: NodeId) -> Span {
        self.nodes[id.0 as usize].span
    }

    /// Adds a token. They have to come in order.
    pub fn token(&mut self, span: Span) {
        self.tokens.push(span);
    }

    /// Adds the body of a function, type or block. They have to come in order.
    pub fn body(&mut self, span: Span) {
        self.bodies.push(span);
    }

    /// Marks code that is only compiled for tests.
    pub fn mark_test(&mut self, span: Span) {
        self.tests.push(span);
    }

    /// Notes a part that could not be fully read.
    pub fn mark_unread(&mut self, unread: Unread) {
        self.unread.push(unread);
    }

    /// Finishes the tree. `root` is the node for the whole file.
    pub fn finish(self, root: NodeId, text: String) -> Tree {
        let line_starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at as u32 + 1))
            .collect();
        Tree {
            text,
            nodes: self.nodes,
            root,
            line_starts,
            tokens: self.tokens,
            bodies: self.bodies,
            tests: self.tests,
            unread: self.unread,
        }
    }
}
