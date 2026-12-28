//! Turns the tree-sitter tree into the shared tree.

use std::borrow::Cow;

use tree_sitter::Node;
use zeroday_ast::{Kind, Literal, NodeId, Span, Tree, TreeBuilder, Unread, Why};

use crate::parser::{Next, Parser, RUST, child, children, is_comment, walk};

/// How deep code can be nested. Real code stays below 130 levels, and going
/// much deeper would overflow the stack.
const MAX_DEPTH: usize = 200;

pub fn translate(text: String) -> Tree {
    let mut parser = Parser::new();
    let Some(parsed) = parser.parse(&join_first_attribute(&text)) else {
        return unread_file(text);
    };
    let mut translator = Translator {
        text: &text,
        parser,
        out: TreeBuilder::default(),
        shift: 0,
        macro_level: 0,
        depth: 0,
    };
    translator.tokens(parsed.root_node());
    translator.broken_parts(parsed.root_node());
    let root = translator.any(parsed.root_node());
    let out = translator.out;
    out.finish(root, text)
}

fn unread_file(text: String) -> Tree {
    let span = Span {
        start: 0,
        end: text.len() as u32,
    };
    let mut out = TreeBuilder::default();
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

fn skip_space_and_comments(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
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

pub struct Translator<'s> {
    /// The whole file.
    pub text: &'s str,
    pub parser: Parser,
    pub out: TreeBuilder,
    /// What to add to a position in the parsed text to get one in the file.
    /// They only differ inside macros, which are parsed on their own.
    pub shift: i64,
    /// How many macros we are in.
    pub macro_level: usize,
    /// How many levels deep we are.
    depth: usize,
}

impl<'s> Translator<'s> {
    pub fn span(&self, node: Node) -> Span {
        let place = |byte: usize| {
            let byte = (byte as i64 + self.shift).clamp(0, self.text.len() as i64);
            byte as u32
        };
        Span {
            start: place(node.start_byte()),
            end: place(node.end_byte()),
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
    fn name(&self, node: Node) -> Span {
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
                return Next::Skip;
            }
            if matches!(
                node.kind(),
                "block" | "declaration_list" | "field_declaration_list" | "enum_variant_list"
            ) {
                self.out.body(self.span(node));
            }
            if node.child_count() == 0 && !node.byte_range().is_empty() {
                self.out.token(self.span(node));
            }
            Next::Children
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

    fn all(&mut self, nodes: Vec<Node>) -> Vec<NodeId> {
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
            .unwrap_or_else(|| Span {
                end: self.span(node).start,
                ..self.span(node)
            })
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
        let mut attributes = Vec::new();
        let mut is_test = false;
        for node in nodes {
            match node.kind() {
                "attribute_item" => {
                    is_test |= self.marks_test(node);
                    attributes.push(self.any(node));
                }
                "inner_attribute_item" => {
                    if self.marks_test(node)
                        && let Some(around) = node.parent()
                    {
                        self.out.mark_test(self.span(around));
                    }
                    items.push(self.any(node));
                }
                _ => {
                    let item = translate(self, node);
                    if is_test {
                        self.out.mark_test(self.out.span(item));
                    }
                    self.out.attach(item, std::mem::take(&mut attributes));
                    is_test = false;
                    items.push(item);
                }
            }
        }
        items.extend(attributes);
        items
    }

    /// Translates everything the caller did not, such as type parameters.
    fn attach_rest(&mut self, id: NodeId, node: Node, done: &[&str]) {
        let mut rest = Vec::new();
        for (index, part) in node.children(&mut node.walk()).enumerate() {
            let field = node.field_name_for_child(index as u32);
            if matches!(
                part.kind(),
                "type_parameters" | "where_clause" | "trait_bounds"
            ) && field.is_none_or(|field| !done.contains(&field))
            {
                rest.push(self.any(part));
            }
        }
        self.out.attach(id, rest);
    }

    /// Whether an attribute means the code is only compiled for tests.
    fn marks_test(&self, item: Node) -> bool {
        let Some(attribute) = child(item, "attribute") else {
            return false;
        };
        let Some(path) = attribute.named_child(0) else {
            return false;
        };
        let name = path.child_by_field_name("name").unwrap_or(path);
        match self.text(name) {
            "test" | "bench" | "rstest" => true,
            "cfg" => attribute
                .child_by_field_name("arguments")
                .is_some_and(|condition| self.needs_test(condition, false, 0)),
            _ => false,
        }
    }

    /// Whether a condition such as `all(test, unix)` is only true in tests.
    fn needs_test(&self, condition: Node, any: bool, depth: usize) -> bool {
        if depth == MAX_DEPTH {
            return false;
        }
        let parts = children(condition);
        let mut results = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            if part.kind() != "identifier" {
                continue;
            }
            let inner = parts.get(index + 1).filter(|n| n.kind() == "token_tree");
            results.push(match (self.text(*part), inner) {
                ("test", None) => true,
                ("all", Some(inner)) => self.needs_test(*inner, false, depth + 1),
                ("any", Some(inner)) => self.needs_test(*inner, true, depth + 1),
                _ => false,
            });
        }
        match any {
            true => !results.is_empty() && results.iter().all(|&needs| needs),
            false => results.contains(&true),
        }
    }

    /// Translates any node except a pattern.
    pub fn any(&mut self, node: Node) -> NodeId {
        self.deeper(node, Self::translate)
    }

    pub fn pattern(&mut self, node: Node) -> NodeId {
        self.deeper(node, Self::translate_pattern)
    }

    /// Goes one level deeper, unless the code is nested too deeply.
    fn deeper(&mut self, node: Node, translate: fn(&mut Self, Node) -> NodeId) -> NodeId {
        if self.depth == MAX_DEPTH {
            let span = self.span(node);
            self.out.mark_unread(Unread {
                span,
                why: Why::TooDeep,
            });
            return self.missing(node);
        }
        self.depth += 1;
        let id = translate(self, node);
        self.depth -= 1;
        id
    }

    fn translate(&mut self, node: Node) -> NodeId {
        let kind = match node.kind() {
            "source_file" => Kind::File {
                items: self.list(children(node)),
            },
            "mod_item" => Kind::Module {
                name: self.name_field(node, "name"),
                items: node
                    .child_by_field_name("body")
                    .map(|body| self.list(children(body))),
            },
            "function_item" | "function_signature_item" => return self.function(node),
            "struct_item" | "enum_item" | "union_item" => return self.type_def(node),
            "enum_variant" => Kind::Variant {
                name: self.name_field(node, "name"),
                parts: self.parts(node),
            },
            "field_declaration" => Kind::FieldDef {
                name: Some(self.name_field(node, "name")),
                ty: self.needed(node, "type"),
            },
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
            "const_item" | "static_item" => Kind::Global {
                name: self.name_field(node, "name"),
                mutable: child(node, "mutable_specifier").is_some(),
                ty: self.field(node, "type"),
                value: self.field(node, "value"),
            },
            "use_declaration" => return self.imports(node),
            "extern_crate_declaration" => Kind::Import {
                path: vec![self.name_field(node, "name")],
                alias: node.child_by_field_name("alias").map(|n| self.name(n)),
                star: false,
            },
            "attribute_item" | "inner_attribute_item" => return self.attribute(node),
            "macro_invocation" => return self.macro_call(node),
            // What it creates is only known to the compiler.
            "macro_definition" => Kind::Other {
                name: "macro_definition",
                children: Vec::new(),
            },

            "block" => self.block(node),
            "expression_statement" | "parenthesized_expression" | "match_pattern" => {
                match children(node).first() {
                    Some(&inner) => return self.any(inner),
                    None => return self.missing(node),
                }
            }
            "let_declaration" => Kind::Let {
                pattern: self.pattern_field(node, "pattern"),
                ty: self.field(node, "type"),
                value: self.field(node, "value"),
                otherwise: self.field(node, "alternative"),
            },
            "assignment_expression" => Kind::Assign {
                target: self.needed(node, "left"),
                op: None,
                value: self.needed(node, "right"),
            },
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
            "match_arm" => self.arm(node),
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
            "field_initializer" => Kind::Named {
                name: self.name_field(node, "field"),
                value: self.needed(node, "value"),
            },
            "shorthand_field_initializer" => {
                let name = child(node, "identifier").unwrap_or(node);
                Kind::Named {
                    name: self.name(name),
                    value: self.any(name),
                }
            }
            "index_expression" => {
                let parts = self.all(children(node));
                match parts[..] {
                    [of, index] => Kind::Index { of, index },
                    _ => other(node, parts),
                }
            }
            "tuple_expression" | "array_expression" | "unit_expression" => Kind::List {
                items: self.list(children(node)),
            },
            "unary_expression" => match (node.child(0), self.only_child(node)) {
                (Some(op), Some(value)) => Kind::Unary {
                    op: self.span(op),
                    value,
                },
                _ => return self.missing(node),
            },
            "binary_expression" => Kind::Binary {
                left: self.needed(node, "left"),
                op: self.name_field(node, "operator"),
                right: self.needed(node, "right"),
            },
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
                    "try_expression" => Kind::Try { value },
                    "await_expression" => Kind::Await { value },
                    _ => Kind::Async { body: value },
                }
            }
            "closure_expression" => Kind::Closure {
                params: node
                    .child_by_field_name("parameters")
                    .map(|params| self.params(params))
                    .unwrap_or_default(),
                result: self.field(node, "return_type"),
                body: self.needed(node, "body"),
            },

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

            _ => {
                let children = self.list(children(node));
                other(node, children)
            }
        };
        self.add(node, kind)
    }

    fn only_child(&mut self, node: Node) -> Option<NodeId> {
        children(node).last().map(|&child| self.any(child))
    }

    fn add_with_rest(&mut self, node: Node, kind: Kind) -> NodeId {
        let id = self.add(node, kind);
        self.attach_rest(id, node, &[]);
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

    fn params(&mut self, node: Node) -> Vec<NodeId> {
        let translate = match node.kind() {
            "closure_parameters" => Self::closure_param,
            _ => Self::param,
        };
        self.list_with(children(node), translate)
    }

    fn param(&mut self, node: Node) -> NodeId {
        let kind = match node.kind() {
            "self_parameter" => Kind::Param {
                pattern: self.pattern(child(node, "self").unwrap_or(node)),
                ty: None,
            },
            "parameter" => Kind::Param {
                pattern: self.pattern_field(node, "pattern"),
                ty: self.field(node, "type"),
            },
            _ => return self.any(node),
        };
        self.add(node, kind)
    }

    /// A closure can leave out the types.
    fn closure_param(&mut self, node: Node) -> NodeId {
        if node.kind() == "parameter" {
            return self.param(node);
        }
        let pattern = self.pattern(node);
        self.add(node, Kind::Param { pattern, ty: None })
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
        match found[..] {
            [only] => only,
            _ => {
                let kind = other(node, found);
                self.add(node, kind)
            }
        }
    }

    fn collect_imports(&mut self, node: Node, before: &[Span], found: &mut Vec<NodeId>) {
        let join = |path: Vec<Span>| [before, &path].concat();
        let kind = match node.kind() {
            "use_list" => {
                for part in children(node) {
                    self.collect_imports(part, before, found);
                }
                return;
            }
            "scoped_use_list" => {
                let path = node.child_by_field_name("path");
                let path = join(path.map(|p| self.path(p).0).unwrap_or_default());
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
        let mut types = Vec::new();
        let segments = match node.kind() {
            "scoped_identifier" | "scoped_type_identifier" => {
                let mut names = vec![self.name_field(node, "name")];
                let mut rest = node.child_by_field_name("path");
                while let Some(path) = rest.filter(|path| path.kind() == node.kind()) {
                    names.push(self.name_field(path, "name"));
                    rest = path.child_by_field_name("path");
                }
                let mut segments = Vec::new();
                if let Some(path) = rest {
                    (segments, types) = self.path(path);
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

    fn block(&mut self, node: Node) -> Kind {
        let nodes = children(node);
        let has_value = nodes.last().is_some_and(|last| match last.kind() {
            "expression_statement" => !self.text(*last).ends_with(';'),
            "macro_definition" => false,
            kind => !kind.ends_with("_item") && !kind.ends_with("_declaration"),
        });
        let mut body = self.list(nodes);
        let value = if has_value { body.pop() } else { None };
        Kind::Block {
            label: self.label(node),
            body,
            value,
        }
    }

    /// `a && let b = c && d`, read from left to right.
    fn let_chain(&mut self, node: Node) -> NodeId {
        let mut cursor = node.walk();
        let ops: Vec<Span> = node
            .children(&mut cursor)
            .filter(|part| part.kind() == "&&")
            .map(|op| self.span(op))
            .collect();
        let parts = self.all(children(node));
        if parts.is_empty() || parts.len() > MAX_DEPTH {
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
            "identifier" if !self.text(node).starts_with(char::is_uppercase) => Kind::Binding {
                name: self.name(node),
                inner: None,
            },
            "self" | "shorthand_field_identifier" => Kind::Binding {
                name: self.name(node),
                inner: None,
            },
            "mut_pattern" | "ref_pattern" | "reference_pattern" => match children(node).last() {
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
                    inner: Some(self.pattern(inner)),
                }
            }
            "or_pattern" => Kind::AnyOf {
                options: self.patterns(children(node)),
            },
            "tuple_pattern" | "slice_pattern" => Kind::Pattern {
                path: None,
                parts: self.patterns(children(node)),
            },
            "tuple_struct_pattern" | "struct_pattern" => {
                let ty = node.child_by_field_name("type");
                let parts = children(node);
                let parts = parts.into_iter().filter(|&part| Some(part) != ty).collect();
                Kind::Pattern {
                    path: ty.map(|ty| self.any(ty)),
                    parts: self.patterns(parts),
                }
            }
            "field_pattern" => {
                let Some(inner) = node.child_by_field_name("pattern") else {
                    let name = node.child_by_field_name("name").unwrap_or(node);
                    let value = self.pattern(name);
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

    fn patterns(&mut self, nodes: Vec<Node>) -> Vec<NodeId> {
        nodes.into_iter().map(|node| self.pattern(node)).collect()
    }
}

pub fn other(node: Node, children: Vec<NodeId>) -> Kind {
    Kind::Other {
        name: RUST.node_kind_for_id(node.kind_id()).unwrap_or("unknown"),
        children,
    }
}

/// The patterns `_` and `..`, which match everything.
fn nothing() -> Kind {
    Kind::Pattern {
        path: None,
        parts: Vec::new(),
    }
}
