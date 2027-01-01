//! Turns the tree-sitter tree into the shared tree.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::time::Duration;

use tree_sitter::Node;
use zeroday_ast::{Kind, Literal, Marks, NodeId, Span, Tree, TreeBuilder, Unread, Why};

use crate::parser::{
    Next, Parser, RUST, after_mut, child, children, is_comment, is_only_brackets, walk,
};
use crate::steps::Rust;

/// How deep code can be nested. Each `&&` of an `if let` chain counts too. Real code stays below 130
/// levels, and going much deeper would overflow the stack.
pub(crate) const MAX_DEPTH: usize = 200;

/// How many parts a name such as `a::b::c` can have.
const MAX_PATH: usize = 64;

/// Attributes that turn a function into a test.
const TEST_ATTRIBUTES: [&str; 14] = [
    "test",
    "bench",
    "rstest",
    "test_case",
    "test_log::test",
    "tokio::test",
    "async_std::test",
    "actix_rt::test",
    "actix_web::test",
    "sqlx::test",
    "smol_potat::test",
    "wasm_bindgen_test",
    "quickcheck",
    "test_strategy::proptest",
];

/// Reads a file, but stops if parsing takes longer than `limit`.
pub fn translate(text: String, limit: Duration) -> Tree {
    let mut parser = Parser::with_limit(limit);
    let Some((written, parsed)) = parse(&mut parser, &text) else {
        return unread_file(text);
    };
    let mut translator = Translator {
        text: &text,
        parser,
        out: TreeBuilder::new(&Rust),
        shift: 0,
        window: 0..text.len(),
        macro_level: 0,
        open: 0,
        is_in_settings: false,
        depth: 0,
        other_names: HashSet::new(),
    };
    translator.other_names = translator.other_names(parsed.root_node());
    translator.tokens(written.root_node());
    translator.broken_parts(parsed.root_node());
    let root = translator.any(parsed.root_node());
    translator.out.finish(root, text)
}

/// Gives the tree with every sign as it was written, and the one to read.
fn parse(parser: &mut Parser, text: &str) -> Option<(tree_sitter::Tree, tree_sitter::Tree)> {
    let code = join_first_attribute(text);
    let written = parser.parse_as_written(&code)?;
    let parsed = parser.corrected(written.clone(), &code);
    Some((written, parsed))
}

fn unread_file(text: String) -> Tree {
    let span = Span {
        start: 0,
        end: text.len() as u32,
    };
    let mut out = TreeBuilder::new(&Rust);
    let root = out.add(Kind::File { items: Vec::new() }, span);
    out.mark_unread(Unread {
        span,
        why: Why::TooSlow,
    });
    out.finish(root, text)
}

/// Rust reads `#! [allow(x)] fn f() {}` at the top of a file as an attribute and
/// a function. The parser takes the whole line for a `#!/bin/sh` line, so we
/// move the space to the front, where it does no harm.
fn join_first_attribute(text: &str) -> Cow<'_, str> {
    let start = text.len() - text.trim_start_matches('\u{feff}').len();
    let Some(after) = text[start..].strip_prefix("#!") else {
        return Cow::Borrowed(text);
    };
    let rest = skip_space_and_comments(after);
    let gap = after.len() - rest.len();
    if gap == 0 || !rest.starts_with('[') {
        return Cow::Borrowed(text);
    }
    Cow::Owned(format!("{}{}#!{rest}", &text[..start], " ".repeat(gap)))
}

pub fn skip_space_and_comments(mut text: &str) -> &str {
    loop {
        text = text.trim_start_matches(is_space);
        if text.starts_with("//") {
            text = text.find('\n').map_or("", |end| &text[end..]);
        } else if text.starts_with("/*") {
            let mut depth = 0;
            let bytes = text.as_bytes();
            let mut at = 0;
            while at < bytes.len() {
                match bytes.get(at..at + 2) {
                    Some(b"/*") => (depth, at) = (depth + 1, at + 2),
                    Some(b"*/") => (depth, at) = (depth - 1, at + 2),
                    _ => at += 1,
                }
                if depth == 0 {
                    break;
                }
            }
            text = &text[at..];
        } else {
            return text;
        }
    }
}

/// What Rust sees as a space. Not the same as `char::is_whitespace`.
fn is_space(letter: char) -> bool {
    matches!(
        letter,
        '\t'..='\r' | ' ' | '\u{85}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}'
    )
}

pub struct Translator<'s> {
    /// The whole file.
    pub text: &'s str,
    pub parser: Parser,
    pub out: TreeBuilder,
    /// What to add to a position in the parsed text to get one in the file.
    /// They only differ inside macros, which are parsed on their own.
    pub shift: i64,
    /// The part of the file that is being parsed. Inside macros, the parsed text
    /// has a few letters more, and those are nowhere in the file.
    pub window: Range<usize>,
    /// How many macros we are in.
    pub macro_level: usize,
    /// How much code is parsed at the moment because of macros.
    pub open: usize,
    /// Whether we are in the brackets of an attribute, where `a = b` is a setting.
    pub is_in_settings: bool,
    /// How many levels deep we are.
    depth: usize,
    /// Names such as `test` that are not the usual ones in this file.
    other_names: HashSet<String>,
}

impl<'s> Translator<'s> {
    pub fn span(&self, node: Node) -> Span {
        let place = |byte: usize| {
            let byte = (byte as i64 + self.shift).max(0) as usize;
            byte.clamp(self.window.start, self.window.end)
        };
        // A span must not cut a letter in half.
        Span {
            start: self.text.floor_char_boundary(place(node.start_byte())) as u32,
            end: self.text.ceil_char_boundary(place(node.end_byte())) as u32,
        }
    }

    pub fn text(&self, node: Node) -> &'s str {
        self.source(self.span(node))
    }

    /// The text of a span in the file.
    pub fn source(&self, span: Span) -> &'s str {
        &self.text[span.start as usize..span.end as usize]
    }

    /// The span of a name. `r#type` is called `type`.
    pub fn name(&self, node: Node) -> Span {
        let mut span = self.span(node);
        if self.text(node).starts_with("r#") {
            span.start += 2;
        }
        span
    }

    pub fn add(&mut self, node: Node, kind: Kind) -> NodeId {
        let span = self.span(node);
        self.out.add(kind, span)
    }

    fn tokens(&mut self, root: Node) {
        walk(root, |node| {
            if is_comment(node) {
                let mut span = self.span(node);
                // The grammar adds the line break to `///` comments.
                span.end = span.start + self.source(span).trim_end().len() as u32;
                self.out.comment(span);
                return Next::Skip;
            }
            if matches!(
                node.kind(),
                "block" | "declaration_list" | "field_declaration_list" | "enum_variant_list"
            ) {
                self.out.body(self.span(node));
            }
            let is_whole = matches!(
                node.kind(),
                "string_literal" | "raw_string_literal" | "char_literal" | "lifetime"
            );
            if (is_whole || node.child_count() == 0) && !node.byte_range().is_empty() {
                self.out.token(self.span(node));
            }
            match is_whole {
                true => Next::Skip,
                false => Next::Children,
            }
        });
    }

    fn broken_parts(&mut self, root: Node) {
        if !root.has_error() {
            return;
        }
        walk(root, |node| {
            if !node.is_error() && !node.is_missing() {
                return Next::Children;
            }
            let span = self.span(node);
            self.out.mark_unread(Unread {
                span,
                why: Why::Syntax,
            });
            Next::Skip
        });
    }

    pub fn all(&mut self, nodes: Vec<Node>) -> Vec<NodeId> {
        nodes.into_iter().map(|node| self.any(node)).collect()
    }

    fn field(&mut self, node: Node, name: &str) -> Option<NodeId> {
        node.child_by_field_name(name).map(|child| self.any(child))
    }

    /// A field the grammar always fills. Broken code can still leave it out.
    fn needed(&mut self, node: Node, name: &str) -> NodeId {
        self.field(node, name).unwrap_or_else(|| self.missing(node))
    }

    pub fn missing(&mut self, node: Node) -> NodeId {
        self.add(
            node,
            Kind::Other {
                name: "missing",
                children: Vec::new(),
            },
        )
    }

    fn name_field(&self, node: Node, name: &str) -> Span {
        node.child_by_field_name(name)
            .map(|child| self.name(child))
            .unwrap_or_else(|| self.start_of(node))
    }

    fn label(&self, node: Node) -> Option<Span> {
        child(node, "label").map(|label| self.span(label))
    }

    /// Translates a list of definitions or statements.
    pub fn list(&mut self, nodes: Vec<Node>) -> Vec<NodeId> {
        self.list_with(nodes, Self::any)
    }

    /// Translates a list. Attributes such as `#[test]` become children of what
    /// they are written above.
    fn list_with(
        &mut self,
        nodes: Vec<Node>,
        translate: fn(&mut Self, Node) -> NodeId,
    ) -> Vec<NodeId> {
        let mut items = Vec::new();
        let mut above = Vec::new();
        let mut attributes = Vec::new();
        let mut around = None;
        for node in nodes {
            match node.kind() {
                "attribute_item" => {
                    above.push(node);
                    attributes.push(self.any(node));
                }
                "inner_attribute_item" => {
                    let code = *around.get_or_insert_with(|| self.code_around(node));
                    self.note_attributes(&[node], code);
                    items.push(self.any(node));
                }
                _ => {
                    let item = translate(self, node);
                    let mut code = self.out.span(item);
                    if let Some(&first) = attributes.first() {
                        code.start = code.start.min(self.out.span(first).start);
                    }
                    self.note_attributes(&std::mem::take(&mut above), code);
                    self.out.attach(item, std::mem::take(&mut attributes));
                    items.push(item);
                }
            }
        }
        items.extend(attributes);
        items
    }

    /// In some places, attributes are part of what they belong to.
    fn add_with_attributes(&mut self, node: Node, kind: Kind) -> NodeId {
        let id = self.add(node, kind);
        self.attach_attributes(id, node, self.out.span(id));
        id
    }

    /// Attaches the attributes that are directly in a node. `code` is what they are about.
    fn attach_attributes(&mut self, id: NodeId, node: Node, code: Span) {
        let all = children(node).into_iter();
        let nodes: Vec<Node> = all.filter(|n| n.kind() == "attribute_item").collect();
        self.note_attributes(&nodes, code);
        let attributes = self.all(nodes);
        self.out.attach(id, attributes);
    }

    /// Attaches the attributes in a list that the grammar does not know. They are not in the
    /// parsed code (see [`crate::plain`]), so they can only be where nothing is.
    fn attach_unknown_attributes(&mut self, list: Node, parts: &[NodeId]) {
        let mut parts = parts.iter().copied().peekable();
        let mut end = self.span(list).start;
        let mut cursor = list.walk();
        for node in list.children(&mut cursor).filter(|node| !is_comment(*node)) {
            let span = self.span(node);
            let gap = Span {
                start: end.min(span.start),
                end: span.start,
            };
            end = span.end;
            while parts
                .next_if(|&part| self.out.span(part).start < span.start)
                .is_some()
            {}
            let attributes = skip_space_and_comments(self.source(gap));
            if !attributes.starts_with('#') {
                continue;
            }
            let code = Span {
                start: gap.end - attributes.len() as u32,
                end: span.end,
            };
            if let Some(&part) = parts.peek()
                && let Some(parsed) = self.parser.parse_as_written(attributes)
            {
                let shift = std::mem::replace(&mut self.shift, i64::from(code.start));
                self.attach_attributes(part, parsed.root_node(), code);
                self.shift = shift;
            }
        }
    }

    /// Translates everything the caller did not, such as type parameters.
    fn attach_rest(&mut self, id: NodeId, node: Node) {
        let is_rest = |part: &Node| {
            matches!(
                part.kind(),
                "type_parameters" | "where_clause" | "trait_bounds"
            )
        };
        let rest: Vec<Node> = children(node).into_iter().filter(is_rest).collect();
        let generics = rest.iter().filter(|n| n.kind() == "type_parameters");
        let generics = generics.flat_map(|&list| children(list));
        // `Page<'a, T>` is used as `Page<User>`, so an `'a` does not count.
        let generics = generics.filter(|one| one.kind() != "lifetime_parameter");
        let names = generics.filter_map(|one| one.child_by_field_name("name"));
        self.out
            .generics(id, names.map(|name| self.name(name)).collect());
        let rest = self.all(rest);
        self.out.attach(id, rest);
    }

    /// Whether this is an attribute such as `#[test]`.
    pub fn is_test_attribute(&self, item: Node) -> bool {
        let path = child(item, "attribute").and_then(|attribute| attribute.named_child(0));
        let Some(name) = path.map(|path| self.text(path)) else {
            return false;
        };
        let start = name.split("::").next().unwrap_or(name);
        TEST_ATTRIBUTES.contains(&name) && !self.other_names.contains(start)
    }

    /// Names of test attributes that mean something else in this file, as after
    /// `use evil::attribute as test`.
    fn other_names(&self, root: Node) -> HashSet<String> {
        let mut found = HashSet::new();
        let mut note = |path: &str, name: &str| {
            let is_test = TEST_ATTRIBUTES
                .iter()
                .any(|test| test.split("::").next() == Some(name));
            // `use rstest::rstest` and `use tokio` are fine.
            let is_usual = path == name
                || path.split("::").all(|part| part == name)
                || TEST_ATTRIBUTES.contains(&path);
            if is_test && !is_usual {
                found.insert(name.to_owned());
            }
        };
        let text = |node: Node, field| node.child_by_field_name(field).map(|n| self.text(n));
        walk(root, |node| {
            let (path, name) = match node.kind() {
                "use_as_clause" => (text(node, "path"), text(node, "alias")),
                "extern_crate_declaration" => (text(node, "name"), text(node, "alias")),
                "scoped_identifier" => (Some(self.text(node)), text(node, "name")),
                // `use evil::{test}`
                "scoped_use_list" => {
                    let path = text(node, "path").unwrap_or_default();
                    let list = node.child_by_field_name("list").map(children);
                    for part in list.into_iter().flatten() {
                        if part.kind() == "identifier" {
                            note(&format!("{path}::{}", self.text(part)), self.text(part));
                        }
                    }
                    return Next::Children;
                }
                // `mod test` does not change `#[test]`, but `mod tokio` changes
                // `#[tokio::test]`.
                "mod_item" => {
                    if let Some(name) = text(node, "name").filter(|name| *name != "test") {
                        note("a module", name);
                    }
                    return Next::Children;
                }
                _ => return Next::Children,
            };
            if let (Some(path), Some(name)) = (path, name) {
                note(path, name);
            }
            Next::Skip
        });
        found
    }

    /// Translates any node except a pattern.
    pub fn any(&mut self, node: Node) -> NodeId {
        let span = self.span(node);
        if span.start == span.end && self.macro_level > 0 {
            return self.missing(node);
        }
        let id = self.deeper(node, |this| this.translate(node));
        id.unwrap_or_else(|| self.missing(node))
    }

    pub fn pattern(&mut self, node: Node) -> NodeId {
        let id = self.deeper(node, |this| this.translate_pattern(node));
        id.unwrap_or_else(|| self.missing(node))
    }

    /// Goes one level deeper, unless the code is nested too deeply.
    fn deeper<T>(&mut self, node: Node, work: impl FnOnce(&mut Self) -> T) -> Option<T> {
        if self.depth == MAX_DEPTH {
            self.too_deep(node);
            return None;
        }
        self.depth += 1;
        let result = work(self);
        self.depth -= 1;
        Some(result)
    }

    fn too_deep(&mut self, node: Node) {
        let span = self.span(node);
        self.out.mark_unread(Unread {
            span,
            why: Why::TooDeep,
        });
    }

    fn translate(&mut self, node: Node) -> NodeId {
        let kind = match node.kind() {
            "source_file" => Kind::File {
                items: self.list(children(node)),
            },
            "mod_item" => {
                let kind = Kind::Module {
                    name: self.name_field(node, "name"),
                    items: node
                        .child_by_field_name("body")
                        .map(|body| self.list(children(body))),
                };
                return self.add_with_rest(node, kind);
            }
            "function_item" | "function_signature_item" => return self.function(node),
            "struct_item" | "enum_item" | "union_item" => return self.type_def(node),
            "enum_variant" => Kind::Variant {
                name: self.name_field(node, "name"),
                parts: self.parts(node),
            },
            "field_declaration" => {
                let kind = Kind::FieldDef {
                    name: Some(self.name_field(node, "name")),
                    ty: self.needed(node, "type"),
                };
                return self.add_with_rest(node, kind);
            }
            "type_item" => {
                let kind = Kind::TypeAlias {
                    name: self.name_field(node, "name"),
                    ty: self.needed(node, "type"),
                };
                return self.add_with_rest(node, kind);
            }
            "trait_item" => {
                let kind = Kind::Interface {
                    name: self.name_field(node, "name"),
                    items: self.body_items(node),
                };
                return self.add_with_rest(node, kind);
            }
            "impl_item" => {
                let kind = Kind::Impl {
                    interface: self.field(node, "trait"),
                    target: self.needed(node, "type"),
                    items: self.body_items(node),
                };
                return self.add_with_rest(node, kind);
            }
            "const_item" | "static_item" => {
                let kind = Kind::Global {
                    name: self.name_field(node, "name"),
                    mutable: child(node, "mutable_specifier").is_some(),
                    ty: self.field(node, "type"),
                    value: self.field(node, "value"),
                };
                return self.add_with_rest(node, kind);
            }
            "foreign_mod_item" => {
                let kind = other(node, self.body_items(node));
                return self.add_marked(node, kind);
            }
            "use_declaration" => return self.imports(node),
            "extern_crate_declaration" => {
                let kind = Kind::Import {
                    path: vec![self.name_field(node, "name")],
                    alias: node.child_by_field_name("alias").map(|n| self.name(n)),
                    star: false,
                };
                return self.add_with_rest(node, kind);
            }
            "attribute_item" | "inner_attribute_item" => return self.attribute(node),
            "macro_invocation" => return self.macro_call(node),
            "macro_definition" => return self.macro_rules(node),

            "block" => self.block(node),
            "expression_statement" | "parenthesized_expression" | "match_pattern" => {
                match children(node).first() {
                    Some(&inner) => return self.any(inner),
                    None => return self.missing(node),
                }
            }
            // The brackets in `&(dyn A + Send)` mean nothing.
            "tuple_type" if is_only_brackets(node) => {
                return self.any(children(node)[0]);
            }
            "let_declaration" => Kind::Let {
                pattern: match node.child_by_field_name("alternative") {
                    Some(_) => self.pattern_field(node, "pattern"),
                    None => self.sure_pattern(node),
                },
                ty: self.field(node, "type"),
                value: self.field(node, "value"),
                otherwise: self.field(node, "alternative"),
            },
            "assignment_expression" => self.assignment(node),
            "compound_assignment_expr" => Kind::Assign {
                target: self.needed(node, "left"),
                op: Some(self.name_field(node, "operator")),
                value: self.needed(node, "right"),
            },
            "if_expression" => Kind::If {
                condition: self.needed(node, "condition"),
                then: self.needed(node, "consequence"),
                otherwise: node
                    .child_by_field_name("alternative")
                    .and_then(|clause| children(clause).first().copied())
                    .map(|body| self.any(body)),
            },
            "let_condition" => Kind::LetCondition {
                pattern: self.pattern_field(node, "pattern"),
                value: self.needed(node, "value"),
            },
            "let_chain" => return self.let_chain(node),
            "loop_expression" => Kind::Loop {
                label: self.label(node),
                body: self.needed(node, "body"),
            },
            "while_expression" => Kind::While {
                label: self.label(node),
                condition: self.needed(node, "condition"),
                body: self.needed(node, "body"),
            },
            "for_expression" => Kind::For {
                label: self.label(node),
                pattern: self.pattern_field(node, "pattern"),
                over: self.needed(node, "value"),
                body: self.needed(node, "body"),
            },
            "match_expression" => Kind::Match {
                on: self.needed(node, "value"),
                arms: node
                    .child_by_field_name("body")
                    .map(|body| self.list(children(body)))
                    .unwrap_or_default(),
            },
            "match_arm" => {
                let kind = self.arm(node);
                return self.add_with_attributes(node, kind);
            }
            "return_expression" => Kind::Return {
                value: self.only_child(node),
            },
            "break_expression" => Kind::Break {
                label: self.label(node),
                value: self.only_child(node),
            },
            "continue_expression" => Kind::Continue {
                label: self.label(node),
            },

            "identifier" | "self" | "super" | "crate" | "scoped_identifier"
            | "generic_function" => {
                let (segments, types) = self.path(node);
                Kind::Path { segments, types }
            }
            "string_literal" | "raw_string_literal" => Kind::Literal(Literal::Text),
            "integer_literal" | "float_literal" | "negative_literal" => {
                Kind::Literal(Literal::Number)
            }
            "boolean_literal" => Kind::Literal(Literal::Bool),
            "char_literal" => Kind::Literal(Literal::Char),
            "call_expression" => self.call(node),
            "field_expression" => Kind::Field {
                of: self.needed(node, "value"),
                name: self.name_field(node, "field"),
            },
            "struct_expression" => self.new_struct(node),
            "field_initializer" => {
                let kind = Kind::Named {
                    name: self.name_field(node, "field"),
                    value: self.needed(node, "value"),
                };
                return self.add_with_attributes(node, kind);
            }
            "shorthand_field_initializer" => {
                let name = child(node, "identifier").unwrap_or(node);
                let kind = Kind::Named {
                    name: self.name(name),
                    value: self.any(name),
                };
                return self.add_with_attributes(node, kind);
            }
            "index_expression" => {
                let parts = self.all(children(node));
                match parts[..] {
                    [of, index] => Kind::Index { of, index },
                    _ => other(node, parts),
                }
            }
            "tuple_expression" | "array_expression" | "unit_expression" => {
                list_or_repeat(node, self.list(children(node)))
            }
            "unary_expression" if self.text(node).starts_with('&') => {
                // It was changed for the parser, see `with_plain_signs`.
                let after = skip_space_and_comments(&self.text(node)[1..]);
                Kind::Borrow {
                    mutable: after_mut(after).is_some(),
                    value: match self.only_child(node) {
                        Some(value) => value,
                        None => return self.missing(node),
                    },
                }
            }
            "unary_expression" => match (node.child(0), self.only_child(node)) {
                (Some(op), Some(value)) => Kind::Unary {
                    op: self.span(op),
                    value,
                },
                _ => return self.missing(node),
            },
            "binary_expression" => self.binary(node),
            "reference_expression" => Kind::Borrow {
                mutable: child(node, "mutable_specifier").is_some(),
                value: self.needed(node, "value"),
            },
            "type_cast_expression" => Kind::Cast {
                value: self.needed(node, "value"),
                ty: self.needed(node, "type"),
            },
            "try_expression" | "await_expression" | "async_block" => {
                let Some(value) = self.only_child(node) else {
                    return self.missing(node);
                };
                match node.kind() {
                    "try_expression" => Kind::OrReturn { value },
                    "await_expression" => Kind::Await { value },
                    _ => Kind::Async { body: value },
                }
            }
            "closure_expression" => {
                let kind = Kind::Closure {
                    params: node
                        .child_by_field_name("parameters")
                        .map(|params| self.params(params))
                        .unwrap_or_default(),
                    result: self.field(node, "return_type"),
                    body: self.needed(node, "body"),
                };
                return self.add_marked(node, kind);
            }

            "type_identifier"
            | "primitive_type"
            | "scoped_type_identifier"
            | "generic_type"
            | "generic_type_with_turbofish"
            | "qualified_type"
            | "bracketed_type" => {
                let (segments, types) = self.path(node);
                Kind::NamedType { segments, types }
            }
            "reference_type" => match self.only_child(node) {
                Some(inner) => return inner,
                None => return self.missing(node),
            },

            _ => self.other_code(node),
        };
        self.add(node, kind)
    }

    fn only_child(&mut self, node: Node) -> Option<NodeId> {
        children(node).last().map(|&child| self.any(child))
    }

    fn add_with_rest(&mut self, node: Node, kind: Kind) -> NodeId {
        let id = self.add_marked(node, kind);
        self.attach_rest(id, node);
        id
    }

    fn add_marked(&mut self, node: Node, kind: Kind) -> NodeId {
        let id = self.add(node, kind);
        self.mark(id, node);
        id
    }

    fn body_items(&mut self, node: Node) -> Vec<NodeId> {
        node.child_by_field_name("body")
            .map(|body| self.list(children(body)))
            .unwrap_or_default()
    }

    fn function(&mut self, node: Node) -> NodeId {
        let kind = Kind::Function {
            name: self.name_field(node, "name"),
            params: node
                .child_by_field_name("parameters")
                .map(|params| self.params(params))
                .unwrap_or_default(),
            result: self.field(node, "return_type"),
            body: self.field(node, "body"),
        };
        self.add_with_rest(node, kind)
    }

    /// Notes `pub`, `async` and `unsafe`.
    fn mark(&mut self, id: NodeId, node: Node) {
        let mut marks = Marks::default();
        let words = child(node, "function_modifiers");
        for part in [Some(node), words].into_iter().flatten() {
            for word in part.children(&mut part.walk()) {
                match word.kind() {
                    "visibility_modifier" => {
                        let word = self.text(word);
                        marks.public = word == "pub";
                        marks.shared = !word.contains("self");
                    }
                    "async" => marks.asynchronous = true,
                    "unsafe" => marks.not_safe = true,
                    _ => {}
                }
            }
        }
        self.out.mark(id, marks);
    }

    fn params(&mut self, node: Node) -> Vec<NodeId> {
        let translate = match node.kind() {
            "closure_parameters" => Self::closure_param,
            _ => Self::param,
        };
        let params = self.list_with(patterns_in(node), translate);
        self.attach_unknown_attributes(node, &params);
        params
    }

    fn param(&mut self, node: Node) -> NodeId {
        let kind = match node.kind() {
            "self_parameter" => {
                let is_mutable = child(node, "mutable_specifier").is_some();
                let is_borrowed = node.child(0).is_some_and(|first| first.kind() == "&");
                let name = self.name(child(node, "self").unwrap_or(node));
                let own = Kind::Binding {
                    name,
                    mutable: is_mutable && !is_borrowed,
                    inner: None,
                };
                Kind::Param {
                    pattern: self.out.add(own, name),
                    ty: None,
                    mutable: is_mutable && is_borrowed,
                }
            }
            "parameter" => {
                let ty = node.child_by_field_name("type");
                Kind::Param {
                    pattern: self.sure_pattern(node),
                    ty: ty.map(|ty| self.any(ty)),
                    mutable: ty.is_some_and(is_mutable_reference),
                }
            }
            _ => return self.any(node),
        };
        self.add(node, kind)
    }

    /// A pattern that always fits, so a name in it is a variable. The `mut` in
    /// `let mut name` and `mut name: Type` is next to it in the grammar.
    fn sure_pattern(&mut self, node: Node) -> NodeId {
        let mutable = child(node, "mutable_specifier").is_some();
        match node.child_by_field_name("pattern") {
            Some(name) if name.kind() == "identifier" => self.binding(name, name, mutable),
            _ => self.pattern_field(node, "pattern"),
        }
    }

    /// A variable called `name`. `node` is all of it, such as `mut name`.
    fn binding(&mut self, node: Node, name: Node, mutable: bool) -> NodeId {
        let kind = Kind::Binding {
            name: self.name(name),
            mutable,
            inner: None,
        };
        self.add(node, kind)
    }

    /// A closure can leave out the types.
    fn closure_param(&mut self, node: Node) -> NodeId {
        if node.kind() == "parameter" {
            return self.param(node);
        }
        let pattern = self.pattern(node);
        let kind = Kind::Param {
            pattern,
            ty: None,
            mutable: false,
        };
        self.add(node, kind)
    }

    fn tuple_field(&mut self, node: Node) -> NodeId {
        let ty = self.any(node);
        self.add(node, Kind::FieldDef { name: None, ty })
    }

    fn type_def(&mut self, node: Node) -> NodeId {
        let kind = Kind::TypeDef {
            name: self.name_field(node, "name"),
            parts: self.parts(node),
        };
        self.add_with_rest(node, kind)
    }

    /// The fields or cases of a type.
    fn parts(&mut self, node: Node) -> Vec<NodeId> {
        let Some(body) = node.child_by_field_name("body") else {
            return self.field(node, "value").into_iter().collect();
        };
        match body.kind() {
            "ordered_field_declaration_list" => self.list_with(children(body), Self::tuple_field),
            _ => self.list(children(body)),
        }
    }

    /// `use a::{b, c as d}` becomes one import for `a::b` and one for `a::c`.
    fn imports(&mut self, node: Node) -> NodeId {
        let mut found = Vec::new();
        if let Some(argument) = node.child_by_field_name("argument") {
            self.collect_imports(argument, &[], &mut found);
        }
        for &import in &found {
            self.mark(import, node);
        }
        match found[..] {
            [only] => only,
            _ => {
                let kind = other(node, found);
                self.add(node, kind)
            }
        }
    }

    fn collect_imports(&mut self, node: Node, before: &[Span], found: &mut Vec<NodeId>) {
        // Each import holds its whole path, so a long one with many ends would
        // take a lot of memory.
        if before.len() > MAX_PATH {
            return self.too_deep(node);
        }
        self.deeper(node, |this| this.imports_in(node, before, found));
    }

    fn imports_in(&mut self, node: Node, before: &[Span], found: &mut Vec<NodeId>) {
        let join = |path: Vec<Span>| [before, &path].concat();
        let kind = match node.kind() {
            "use_list" => {
                for part in children(node) {
                    self.collect_imports(part, before, found);
                }
                return;
            }
            "scoped_use_list" => {
                let path = match node.child_by_field_name("path") {
                    Some(path) => self.path(path).0,
                    None => vec![self.start_of(node)],
                };
                let path = join(path);
                if let Some(list) = node.child_by_field_name("list") {
                    self.collect_imports(list, &path, found);
                }
                return;
            }
            "use_wildcard" => Kind::Import {
                path: join(
                    children(node)
                        .first()
                        .map(|&path| self.path(path).0)
                        .unwrap_or_default(),
                ),
                alias: None,
                star: true,
            },
            // In `use a::{self}`, it means `a`.
            "self" if !before.is_empty() => Kind::Import {
                path: before.to_vec(),
                alias: None,
                star: false,
            },
            "use_as_clause" => {
                let path = node.child_by_field_name("path");
                let is_self = path.is_some_and(|path| path.kind() == "self") && !before.is_empty();
                Kind::Import {
                    path: match path {
                        Some(path) if !is_self => join(self.path(path).0),
                        _ => before.to_vec(),
                    },
                    alias: Some(self.name_field(node, "alias")),
                    star: false,
                }
            }
            _ => Kind::Import {
                path: join(self.path(node).0),
                alias: None,
                star: false,
            },
        };
        found.push(self.add(node, kind));
    }

    /// The parts of a name such as `a::b::<T>`, and the types in it.
    pub fn path(&mut self, node: Node) -> (Vec<Span>, Vec<NodeId>) {
        let path = self.deeper(node, |this| this.path_in(node));
        path.unwrap_or_default()
    }

    fn path_in(&mut self, node: Node) -> (Vec<Span>, Vec<NodeId>) {
        let mut types = Vec::new();
        let segments = match node.kind() {
            "scoped_identifier" | "scoped_type_identifier" => {
                let mut names = vec![self.name_field(node, "name")];
                let mut rest = node.child_by_field_name("path");
                while let Some(path) = rest.filter(|path| path.kind() == node.kind()) {
                    names.push(self.name_field(path, "name"));
                    rest = path.child_by_field_name("path");
                }
                if names.len() > MAX_PATH {
                    self.too_deep(node);
                    names.truncate(MAX_PATH);
                }
                let mut segments = Vec::new();
                match rest {
                    Some(path) => (segments, types) = self.path(path),
                    // It starts with `::`.
                    None => segments.push(self.start_of(node)),
                }
                segments.extend(names.into_iter().rev());
                segments
            }
            "generic_type" | "generic_type_with_turbofish" | "generic_function" => {
                let name = node
                    .child_by_field_name("type")
                    .or(node.child_by_field_name("function"));
                let (segments, inner) = name.map(|n| self.path(n)).unwrap_or_default();
                types = inner;
                if let Some(arguments) = node.child_by_field_name("type_arguments") {
                    types.extend(self.all(children(arguments)));
                }
                segments
            }
            "bracketed_type" => match children(node).first() {
                Some(&inner) => return self.path(inner),
                None => Vec::new(),
            },
            // The brackets in `<(Cache)>::show` mean nothing.
            "tuple_type" if is_only_brackets(node) => return self.path(children(node)[0]),
            // `<Cache as Show>::show` is called `Show::show`.
            "qualified_type" => {
                let (segments, inner) = match node.child_by_field_name("alias") {
                    Some(alias) => self.path(alias),
                    None => Default::default(),
                };
                types = inner;
                types.extend(self.field(node, "type"));
                segments
            }
            "identifier" | "type_identifier" | "primitive_type" | "self" | "super" | "crate"
            | "metavariable" => vec![self.name(node)],
            _ => {
                types.push(self.any(node));
                Vec::new()
            }
        };
        (segments, types)
    }

    /// An empty span at the start of a node.
    fn start_of(&self, node: Node) -> Span {
        let start = self.span(node).start;
        Span { start, end: start }
    }

    fn block(&mut self, node: Node) -> Kind {
        let nodes = children(node);
        let has_value = nodes.last().is_some_and(|last| match last.kind() {
            "expression_statement" => !self.text(*last).ends_with(';'),
            "macro_definition" => false,
            kind => !kind.ends_with("_item") && !kind.ends_with("_declaration"),
        });
        // The code in `#[case({ a = 1; a })]` is normal code.
        let is_in_settings = std::mem::replace(&mut self.is_in_settings, false);
        let mut body = self.list(nodes);
        self.is_in_settings = is_in_settings;
        let value = if has_value { body.pop() } else { None };
        Kind::Block {
            label: self.label(node),
            body,
            value,
        }
    }

    fn assignment(&mut self, node: Node) -> Kind {
        let target = node.child_by_field_name("left");
        // The `target_os = "linux"` in `#[cfg(any(target_os = "linux", unix))]`.
        if self.is_in_settings && target.is_some_and(|target| target.kind() == "identifier") {
            return Kind::Named {
                name: self.name_field(node, "left"),
                value: self.needed(node, "right"),
            };
        }
        Kind::Assign {
            target: self.needed(node, "left"),
            op: None,
            value: self.needed(node, "right"),
        }
    }

    fn binary(&mut self, node: Node) -> Kind {
        let left = self.needed(node, "left");
        let right = self.needed(node, "right");
        // The arrow in `m!(fn a() -> b)` is no minus.
        if node.has_error() && child(node, "ERROR").is_some() {
            return other(node, vec![left, right]);
        }
        let op = self.name_field(node, "operator");
        Kind::Binary { left, op, right }
    }

    fn other_code(&mut self, node: Node) -> Kind {
        let children = self.list(children(node));
        // Those of a type such as `fn(u8)`.
        if node.kind() == "parameters" {
            self.attach_unknown_attributes(node, &children);
        }
        other(node, children)
    }

    /// `a && let b = c && d`, read from left to right.
    fn let_chain(&mut self, node: Node) -> NodeId {
        let mut cursor = node.walk();
        let ops: Vec<Span> = node
            .children(&mut cursor)
            .filter(|part| part.kind() == "&&")
            .map(|op| self.span(op))
            .collect();
        // Each `&&` is a level of its own, and the first part is below all of them.
        let is_too_deep = self.depth + ops.len() > MAX_DEPTH;
        let levels = if is_too_deep { 0 } else { ops.len() };
        self.depth += levels;
        let parts = self.all(children(node));
        self.depth -= levels;
        if parts.is_empty() || is_too_deep {
            return self.add(node, other(node, parts));
        }
        let mut parts = parts.into_iter();
        let mut left = parts.next().expect("it was not empty");
        for (right, op) in parts.zip(ops) {
            let span = Span {
                start: self.out.span(left).start,
                end: self.out.span(right).end,
            };
            left = self.out.add(Kind::Binary { op, left, right }, span);
        }
        left
    }

    fn arm(&mut self, node: Node) -> Kind {
        let pattern = node.child_by_field_name("pattern");
        let guard = pattern.and_then(|p| p.child_by_field_name("condition"));
        let shape = pattern.and_then(|p| children(p).into_iter().find(|&c| Some(c) != guard));
        Kind::Arm {
            pattern: match shape {
                Some(shape) => self.pattern(shape),
                // `children` leaves out `_`, because it has no name.
                None => self.add(pattern.unwrap_or(node), nothing()),
            },
            guard: guard.map(|guard| self.any(guard)),
            body: self.needed(node, "value"),
        }
    }

    fn call(&mut self, node: Node) -> Kind {
        let args = node.child_by_field_name("arguments");
        let Some(mut callee) = node.child_by_field_name("function") else {
            let children = self.all(children(node));
            return other(node, children);
        };
        // The grammar reads `break (x)` as if it was `f(x)`.
        if let (Some(args), "break_expression") = (args, callee.kind()) {
            let items = self.list(children(args));
            let value = match items[..] {
                [item] => item,
                _ => self.add(args, Kind::List { items }),
            };
            return Kind::Break {
                label: self.label(callee),
                value: Some(value),
            };
        }
        let mut types = Vec::new();
        let whole = callee;
        if callee.kind() == "generic_function"
            && let Some(inner) = callee.child_by_field_name("function")
            && inner.kind() == "field_expression"
        {
            callee = inner;
        }
        if callee.kind() != "field_expression" {
            return Kind::Call {
                callee: self.any(whole),
                args: self.args(args),
            };
        }
        let receiver = self.needed(callee, "value");
        if let Some(arguments) = whole.child_by_field_name("type_arguments") {
            types = self.all(children(arguments));
        }
        Kind::MethodCall {
            receiver,
            method: self.name_field(callee, "field"),
            types,
            args: self.args(args),
        }
    }

    pub fn args(&mut self, node: Option<Node>) -> Vec<NodeId> {
        node.map(|node| self.list(children(node)))
            .unwrap_or_default()
    }

    fn new_struct(&mut self, node: Node) -> Kind {
        let ty = self.needed(node, "name");
        let mut fields = Vec::new();
        let mut base = None;
        let body = node.child_by_field_name("body");
        for part in body.map(children).unwrap_or_default() {
            match part.kind() {
                "base_field_initializer" => base = self.only_child(part),
                _ => fields.push(self.any(part)),
            }
        }
        Kind::New { ty, fields, base }
    }

    fn pattern_field(&mut self, node: Node, name: &str) -> NodeId {
        match node.child_by_field_name(name) {
            Some(pattern) => self.pattern(pattern),
            None => self.missing(node),
        }
    }

    fn translate_pattern(&mut self, node: Node) -> NodeId {
        let kind = match node.kind() {
            // Constants and enum cases start with a capital, variables do not.
            "identifier" if !self.text(node).starts_with(char::is_uppercase) => {
                return self.binding(node, node, false);
            }
            "self" | "shorthand_field_identifier" => return self.binding(node, node, false),
            "mut_pattern" => match children(node).last() {
                Some(&name) if name.kind() == "identifier" => {
                    return self.binding(name, name, true);
                }
                Some(&inner) => return self.pattern(inner),
                None => return self.missing(node),
            },
            "ref_pattern" | "reference_pattern" => match children(node).last() {
                Some(&inner) => return self.pattern(inner),
                None => return self.missing(node),
            },
            "captured_pattern" => {
                let parts = children(node);
                let (Some(&name), Some(&inner)) = (parts.first(), parts.get(1)) else {
                    // `name @ _`, which matches everything.
                    let name = parts.first().copied().unwrap_or(node);
                    return self.pattern(name);
                };
                Kind::Binding {
                    name: self.name(name),
                    mutable: false,
                    inner: Some(self.pattern(inner)),
                }
            }
            "or_pattern" => Kind::AnyOf {
                options: self.patterns(patterns_in(node)),
            },
            "tuple_pattern" | "slice_pattern" => Kind::Pattern {
                path: None,
                parts: self.patterns(patterns_in(node)),
            },
            "tuple_struct_pattern" | "struct_pattern" => self.pattern_with_path(node),
            "field_pattern" => {
                let Some(inner) = node.child_by_field_name("pattern") else {
                    let name = node.child_by_field_name("name").unwrap_or(node);
                    let mutable = child(node, "mutable_specifier").is_some();
                    let value = self.binding(name, name, mutable);
                    let kind = Kind::Named {
                        name: self.name(name),
                        value,
                    };
                    return self.add(node, kind);
                };
                Kind::Named {
                    name: self.name_field(node, "name"),
                    value: self.pattern(inner),
                }
            }
            "_" | "remaining_field_pattern" => nothing(),
            _ => return self.any(node),
        };
        self.add(node, kind)
    }

    /// `Some(x)` or `User { id, .. }`.
    fn pattern_with_path(&mut self, node: Node) -> Kind {
        let ty = node.child_by_field_name("type");
        let parts = patterns_in(node).into_iter();
        let parts = parts.filter(|&part| Some(part) != ty).collect();
        let path = ty.map(|ty| self.any(ty));
        let parts = self.patterns(parts);
        self.attach_unknown_attributes(node, &parts);
        Kind::Pattern { path, parts }
    }

    fn patterns(&mut self, nodes: Vec<Node>) -> Vec<NodeId> {
        nodes.into_iter().map(|node| self.pattern(node)).collect()
    }
}

pub fn other(node: Node, children: Vec<NodeId>) -> Kind {
    let parsed = RUST.node_kind_for_id(node.kind_id()).unwrap_or("unknown");
    let own = OWN_NAMES.iter().find(|(name, _)| *name == parsed);
    Kind::Other {
        name: own.map_or(parsed, |(_, own)| own),
        children,
    }
}

/// Names from the grammar that rules can use, and what we call them. The rest
/// can change when the parser does.
pub const OWN_NAMES: [(&str, &str); 6] = [
    ("unsafe_block", "unsafe"),
    ("range_expression", "range"),
    ("foreign_mod_item", "extern"),
    ("abstract_type", "impl"),
    ("dynamic_type", "dyn"),
    ("macro_definition", "macro_rules"),
];

/// The children that are patterns. The grammar gives `_` no name.
fn patterns_in(node: Node) -> Vec<Node> {
    let mut parts = children(node);
    let mut cursor = node.walk();
    let all = node.children(&mut cursor);
    parts.extend(all.filter(|part| part.kind() == "_"));
    parts.sort_by_key(Node::start_byte);
    parts
}

/// Whether a type is `&mut T`.
fn is_mutable_reference(ty: Node) -> bool {
    ty.kind() == "reference_type" && child(ty, "mutable_specifier").is_some()
}

/// The patterns `_` and `..`, which match everything.
fn nothing() -> Kind {
    Kind::Pattern {
        path: None,
        parts: Vec::new(),
    }
}

/// Tells `[a, b]` and `[a; b]` apart. This is not in the function that needs it, because that
/// one calls itself, and each variable in there takes up space on the stack.
fn list_or_repeat(node: Node, items: Vec<NodeId>) -> Kind {
    match items[..] {
        [item, count] if node.child_by_field_name("length").is_some() => {
            Kind::Repeat { item, count }
        }
        _ => Kind::List { items },
    }
}
