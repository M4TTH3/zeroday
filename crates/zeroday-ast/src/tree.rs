use std::collections::HashMap;

use crate::Kind;
use crate::condition::Conditions;
use crate::steps::Language;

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
    /// More than any code in a file can take up.
    pub const WHOLE_FILE: Span = Span {
        start: 0,
        end: u32::MAX,
    };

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
    /// Which list of extra children it has. Most nodes have the empty one.
    extra: u32,
}

/// Words in front of a definition.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marks {
    /// `pub`, but not `pub(crate)`.
    pub public: bool,
    /// Any `pub` that lets other modules use it, such as `pub(crate)`.
    pub shared: bool,
    /// `async fn` or `async || x`
    pub asynchronous: bool,
    /// `unsafe fn`, `unsafe impl`, `unsafe trait` or `unsafe extern`
    pub not_safe: bool,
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
    /// The file of a `mod name;` is not in the project.
    NotFound,
    /// There are far too many imports to look up every name.
    TooManyNames,
    /// The file is a part of far too many modules to look at each.
    TooManyModules,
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
    extras: Vec<Vec<NodeId>>,
    marks: HashMap<NodeId, Marks>,
    generics: HashMap<NodeId, Vec<Span>>,
    root: NodeId,
    line_starts: Vec<u32>,
    tokens: Vec<Span>,
    comments: Vec<Span>,
    bodies: Vec<Span>,
    tests: Vec<Span>,
    pub(crate) conditions: Conditions,
    unread: Vec<Unread>,
    language: Option<&'static dyn Language>,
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

    /// Children that the kind has no place for, such as attributes.
    pub fn extra(&self, id: NodeId) -> &[NodeId] {
        &self.extras[self.node(id).extra as usize]
    }

    /// The words in front of a definition.
    pub fn marks(&self, id: NodeId) -> Marks {
        self.marks.get(&id).copied().unwrap_or_default()
    }

    /// The `T` in `fn f<T>()`.
    pub fn generics(&self, id: NodeId) -> &[Span] {
        self.generics.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Every comment, from top to bottom.
    pub fn comments(&self) -> &[Span] {
        &self.comments
    }

    /// The text of a span.
    pub fn text(&self, span: Span) -> &str {
        &self.text[span.start as usize..span.end as usize]
    }

    /// The part of the language that can turn this code into core steps. `None` for a tree that
    /// nobody read from a file.
    pub fn language(&self) -> Option<&'static dyn Language> {
        self.language
    }

    /// How many nodes there are.
    pub fn size(&self) -> usize {
        self.nodes.len()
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
        self.extra(id).iter().for_each(|&child| visit(child));
        self.kind(id).each_child(visit);
    }

    /// The nodes around this one, from the inside out.
    pub fn around(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.node(id).parent, |&id| self.node(id).parent)
    }

    /// The closest function around some code, or the code itself if it is one. If there is
    /// none, the whole item, such as a `const`.
    pub fn item_around(&self, node: NodeId) -> NodeId {
        let mut item = node;
        for id in std::iter::once(node).chain(self.around(node)) {
            match self.kind(id) {
                Kind::Function { .. } => return id,
                Kind::File { .. } | Kind::Module { .. } => return item,
                _ => item = id,
            }
        }
        item
    }

    /// An item with the attributes above it, such as `#[test]`.
    pub fn with_attributes(&self, item: NodeId) -> Span {
        let span = self.node(item).span;
        let extra = self.extra(item).iter();
        let starts = extra.map(|&id| self.node(id).span.start);
        Span {
            start: starts.fold(span.start, u32::min),
            ..span
        }
    }

    /// The smallest node that has a span in it.
    pub fn node_at(&self, span: Span) -> NodeId {
        let mut found = self.root;
        loop {
            let mut next = None;
            self.each_child(found, &mut |child| {
                if self.node(child).span.contains(span) {
                    next = Some(child);
                }
            });
            match next {
                Some(child) => found = child,
                None => return found,
            }
        }
    }

    /// Everything that can be the value of some code, as the last line of each branch of a
    /// `match`. If a branch has no value, that is the whole branch. For code with a label or a
    /// loop, which can give a value with `break`, it is all of that code.
    ///
    /// It does not know what a macro is called, so a `select!` is one value. Use
    /// [`Project::last_values`](crate::Project::last_values) to get what its branches give.
    pub fn branch_values(&self, code: NodeId) -> Vec<NodeId> {
        let mut found = Vec::new();
        let mut todo = vec![code];
        while let Some(id) = todo.pop() {
            match self.kind(id) {
                Kind::Block {
                    label: None,
                    value: Some(value),
                    ..
                } if !self.is_conditional(*value) => todo.push(*value),
                Kind::If {
                    then,
                    otherwise: Some(otherwise),
                    ..
                } => todo.extend([*otherwise, *then]),
                Kind::Match { arms, .. } => todo.extend(arms.iter().rev()),
                Kind::Arm { body, .. } => todo.push(*body),
                _ => found.push(id),
            }
        }
        found
    }

    /// The part that holds the name of something, such as `a::b` in `a::b(1)`.
    pub fn name_node(&self, id: NodeId) -> NodeId {
        match self.kind(id) {
            Kind::Call { callee, .. } => *callee,
            Kind::Macro { path, .. } | Kind::Attribute { path, .. } => *path,
            Kind::New { ty, .. } => *ty,
            _ => id,
        }
    }

    /// The `Page` in `<Page as Show<User>>::show`, if the last name is one that it has itself.
    /// That is not so for the `size` in `<Page as Show>::Row::size`.
    pub(crate) fn type_in_brackets(&self, path: NodeId) -> Option<NodeId> {
        let Kind::Path { segments, types } = self.kind(path) else {
            return None;
        };
        let span = self.node(path).span;
        let before = Span {
            end: segments.last()?.start,
            ..span
        };
        let owner = self.text(before).trim_end().strip_suffix("::")?;
        let is_it = self.text(span).starts_with('<') && owner.trim_end().ends_with('>');
        // Those of the trait come first.
        types.last().copied().filter(|_| is_it)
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

    /// Whether the type of an input is not a reference.
    pub fn is_owned(&self, param: NodeId) -> bool {
        let Kind::Param {
            pattern,
            ty: Some(ty),
            ..
        } = self.kind(param)
        else {
            return false;
        };
        let [param, pattern, ty] = [param, *pattern, *ty].map(|id| self.node(id).span);
        // In some languages, the type comes before the name.
        let start = match pattern.end <= ty.start {
            true => pattern.end,
            false => param.start,
        };
        let end = ty.end;
        let ty = self.text(Span { start, end });
        !ty.trim_start_matches([':', ' ']).starts_with('&')
    }

    /// Whether there is a `&` or `&mut` right in front of a type or a pattern. They are not in
    /// the tree.
    pub fn is_behind_reference(&self, node: NodeId) -> bool {
        self.references_before(node) > 0
    }

    /// How many of these there are, so 2 for the `str` in `&&'a str`.
    pub(crate) fn references_before(&self, node: NodeId) -> usize {
        let before_reference = |text: &str| {
            let before = without_mut(text);
            let is_in_name = |letter: char| letter.is_alphanumeric() || letter == '_';
            // `&'a User`
            let lifetime = before.trim_end_matches(is_in_name).strip_suffix('\'');
            let before = lifetime.unwrap_or(before).trim_end();
            before.strip_suffix('&').map(str::len)
        };
        let start = self.node(node).span.start as usize;
        let ends = std::iter::successors(Some(start), |&end| before_reference(&self.text[..end]));
        ends.skip(1).count()
    }

    /// Whether a variable in a pattern is only a reference, as in `Some(ref name)`.
    pub(crate) fn is_behind_ref(&self, binding: NodeId) -> bool {
        self.before(binding).ends_with("ref")
    }

    /// The text up to a node, without a `mut` right in front of it.
    fn before(&self, node: NodeId) -> &str {
        without_mut(&self.text[..self.node(node).span.start as usize])
    }

    /// Whether the name of a node is `self`.
    pub fn is_self_name(&self, id: NodeId) -> bool {
        let name = self.kind(id).name();
        name.is_some_and(|name| self.text(name) == "self")
    }

    /// Whether this is a function that takes `self`.
    pub fn is_method(&self, function: NodeId) -> bool {
        let first = self.inputs(function).first();
        let first = first.and_then(|&first| self.input(first));
        first.is_some_and(|input| self.is_self_name(input.pattern))
    }

    /// What the code around `inside` asks of a type parameter, such as `Into<String>`
    /// for the `T` in `fn f<T: Into<String>>(name: T)`. That can also be the `impl`.
    /// `None` if there is too much to look at.
    pub fn bounds(&self, inside: NodeId, parameter: &str) -> Option<Vec<NodeId>> {
        self.bounds_about(inside, parameter, |about| about == parameter)
    }

    /// The same for something that a type parameter has, as in `where T::Row: Load`.
    pub(crate) fn bounds_of_part(
        &self,
        inside: NodeId,
        parameter: &str,
        part: &str,
    ) -> Option<Vec<NodeId>> {
        self.bounds_about(inside, parameter, |about| {
            let owner = about.strip_suffix(part);
            let owner = owner.and_then(|owner| owner.strip_suffix("::"));
            // It can also be `<T as Table>::Row`.
            owner.is_some_and(|owner| {
                let long = owner.strip_prefix('<');
                let long = long.and_then(|long| long.trim_start().strip_prefix(parameter));
                owner == parameter || long.is_some_and(|rest| rest.starts_with([' ', '>']))
            })
        })
    }

    fn bounds_about(
        &self,
        inside: NodeId,
        parameter: &str,
        is_it: impl Fn(&str) -> bool,
    ) -> Option<Vec<NodeId>> {
        /// How much code there can be in all the `where` clauses. Real ones are far
        /// shorter, and this is looked at again for each call.
        const MAX_NODES: usize = 500;
        /// The same for the names in `<A, B>`.
        const MAX_GENERICS: usize = 200;

        let text = |id: NodeId| self.text(self.node(id).span);
        let count = self.around(inside).map(|id| self.generics(id).len());
        if count.sum::<usize>() > MAX_GENERICS {
            return None;
        }
        let has_it = |&id: &NodeId| {
            let mut names = self.generics(id).iter();
            names.any(|&name| self.text(name) == parameter)
        };
        let owner = self.around(inside).find(has_it);
        let extra = owner.into_iter().flat_map(|id| self.extra(id)).copied();
        // In an `impl<T> Page<T>`, one method can ask for more, as in `fn show() where T: Show`.
        let is_where = |id: &NodeId| matches!(self.kind(*id), Kind::Other { name, .. } if *name == "where_clause");
        let between = self.around(inside).take_while(|id| Some(*id) != owner);
        let more = between.filter(|_| owner.is_some());
        let more = more.flat_map(|id| self.extra(id)).copied().filter(is_where);
        let extra = extra.chain(more);
        // Both `<T: A>` and `where T: A` have a node with `T` and what it needs.
        let is_about = |&id: &NodeId| {
            let mut first = None;
            self.each_child(id, &mut |child| {
                first.get_or_insert(child);
            });
            matches!(self.kind(id), Kind::Other { .. }) && first.is_some_and(|id| is_it(text(id)))
        };
        let mut nodes = extra.flat_map(|id| self.inside(id));
        let found = nodes.by_ref().take(MAX_NODES).filter(is_about).collect();
        nodes.next().is_none().then_some(found)
    }

    /// The first byte of each line.
    pub fn line_starts(&self) -> &[u32] {
        &self.line_starts
    }

    /// The line a byte is on, counted from 1.
    pub fn line(&self, byte: u32) -> usize {
        self.line_starts.partition_point(|&start| start <= byte)
    }

    /// The words and signs in a span, without spaces and comments. A text such
    /// as `"a b"` is one token.
    pub fn tokens(&self, span: Span) -> &[Span] {
        let first = self.tokens.partition_point(|t| t.start < span.start);
        let count = self.tokens[first..].partition_point(|t| t.end <= span.end);
        &self.tokens[first..first + count]
    }

    /// The `item` in `vec![item; count]`, if this is all that is in the macro. There, it has no
    /// brackets of its own.
    pub fn repeated_in_macro(&self, code: NodeId) -> Option<NodeId> {
        let &Kind::Repeat { item, .. } = self.kind(code) else {
            return None;
        };
        let start = |id| self.tokens(self.node(id).span).first();
        (start(code) == start(item)).then_some(item)
    }

    /// The code in a form that stays the same when only its formatting, its
    /// comments or the inside of a body changes. Used to recognise a finding.
    pub fn signature(&self, span: Span) -> String {
        let mut result = String::new();
        let mut skip_to = 0;
        for &token in self.tokens(span) {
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
        // They are in order and apart, so only the last one that starts before it fits.
        let before = self.tests.partition_point(|test| test.start <= span.start);
        before > 0 && self.tests[before - 1].contains(span)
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
    extras: Vec<Vec<NodeId>>,
    marks: HashMap<NodeId, Marks>,
    generics: HashMap<NodeId, Vec<Span>>,
    tokens: Vec<Span>,
    comments: Vec<Span>,
    bodies: Vec<Span>,
    tests: Vec<Span>,
    pub(crate) conditions: Conditions,
    unread: Vec<Unread>,
    language: Option<&'static dyn Language>,
}

impl TreeBuilder {
    /// An empty tree for code of a language, which knows how to turn it into core steps. With
    /// `default()`, no code has any steps, so nobody finds out what runs before what.
    pub fn new(language: &'static dyn Language) -> Self {
        TreeBuilder {
            language: Some(language),
            ..TreeBuilder::default()
        }
    }

    /// Adds a node and becomes the parent of its children.
    pub fn add(&mut self, kind: Kind, span: Span) -> NodeId {
        let id = NodeId(u32::try_from(self.nodes.len()).expect("files are far smaller"));
        kind.each_child(&mut |child| self.nodes[child.0 as usize].parent = Some(id));
        self.nodes.push(Node {
            kind,
            span,
            parent: None,
            extra: 0,
        });
        id
    }

    /// Adds children that the node's kind has no place for.
    pub fn attach(&mut self, id: NodeId, extra: Vec<NodeId>) {
        if extra.is_empty() {
            return;
        }
        for &child in &extra {
            self.nodes[child.0 as usize].parent = Some(id);
        }
        if self.extras.is_empty() {
            self.extras.push(Vec::new()); // The list for all nodes without any.
        }
        let list = &mut self.nodes[id.0 as usize].extra;
        if *list == 0 {
            *list = self.extras.len() as u32;
            self.extras.push(Vec::new());
        }
        self.extras[*list as usize].extend(extra);
    }

    /// Notes the words in front of a definition.
    pub fn mark(&mut self, id: NodeId, marks: Marks) {
        if marks != Marks::default() {
            self.marks.insert(id, marks);
        }
    }

    /// Notes the names of type parameters.
    pub fn generics(&mut self, id: NodeId, names: Vec<Span>) {
        if !names.is_empty() {
            self.generics.insert(id, names);
        }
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

    /// Adds a comment. They have to come in order.
    pub fn comment(&mut self, span: Span) {
        self.comments.push(span);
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

    /// How many parts could not be fully read so far.
    pub fn unread_count(&self) -> usize {
        self.unread.len()
    }

    /// Forgets the parts after the first `count`.
    pub fn forget_unread(&mut self, count: usize) {
        self.unread.truncate(count);
    }

    /// Finishes the tree. `root` is the node for the whole file.
    pub fn finish(mut self, root: NodeId, text: String) -> Tree {
        if self.extras.is_empty() {
            self.extras.push(Vec::new());
        }
        // A project can have millions of nodes, so the spare room adds up.
        self.nodes.shrink_to_fit();
        self.tokens.shrink_to_fit();
        self.bodies.shrink_to_fit();
        // One in another one says nothing new.
        self.tests
            .sort_by_key(|test| (test.start, std::cmp::Reverse(test.end)));
        self.tests.dedup_by(|test, before| before.contains(*test));
        self.conditions.finish();
        let line_starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at as u32 + 1))
            .collect();
        Tree {
            text,
            nodes: self.nodes,
            extras: self.extras,
            marks: self.marks,
            generics: self.generics,
            root,
            line_starts,
            tokens: self.tokens,
            comments: self.comments,
            bodies: self.bodies,
            tests: self.tests,
            conditions: self.conditions,
            unread: self.unread,
            language: self.language,
        }
    }
}

/// A text without a `mut` at its end.
fn without_mut(text: &str) -> &str {
    let text = text.trim_end();
    text.strip_suffix("mut").unwrap_or(text).trim_end()
}
