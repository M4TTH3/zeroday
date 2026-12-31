//! Reads the code inside macros.
//!
//! The parser sees `format!("{}", x.unwrap())` as loose words. So we take what
//! is between the brackets and parse it again as the arguments of a call. If
//! that fails, we try it as a block of statements, and then as an object such as
//! the one in `json!({ "a": x.unwrap() })`.

use std::ops::Range;

use tree_sitter::{Node, Tree as Parsed};
use zeroday_ast::{Kind, Literal, NodeId, Span, Unread, Why, holes};

use crate::condition::is_cfg_if;
use crate::macro_types::TypeAlone;
use crate::parser::{child, children, is_comment};
use crate::translate::Translator;

/// Macros can be inside each other. Each level is parsed again, so there has
/// to be a limit.
const MAX_LEVELS: usize = 16;

/// How often all of a file can be open at once because of macros in macros.
const MAX_COPIES: usize = 3;

impl Translator<'_> {
    pub fn macro_call(&mut self, node: Node) -> NodeId {
        let Some(name) = node.child_by_field_name("macro") else {
            let kind = crate::translate::other(node, Vec::new());
            return self.add(node, kind);
        };
        let mut args = Vec::new();
        let mut types = Vec::new();
        if let Some(body) = child(node, "token_tree") {
            self.note_choices(self.text(name), body);
            let was_read;
            (args, was_read) = match self.text(name) {
                "cfg" => self.settings(self.span(name), body),
                _ => self.macro_body(self.span(name), body),
            };
            self.add_names_in_text(self.text(name), &mut args);
            if is_cfg_if(self.text(name)) {
                args.splice(0..0, self.conditions_in(body));
            }
            if !was_read {
                self.out.mark_unread(Unread {
                    span: self.span(node),
                    why: Why::Macro(self.span(name)),
                });
                let found = self.types_in(body);
                types = found.iter().filter_map(|ty| self.type_alone(ty)).collect();
            }
        }
        if self.text(name).ends_with("include") {
            self.note_other_file(node, &args);
        }
        let path = self.any(name);
        let call = self.add(node, Kind::Macro { path, args });
        self.out.attach(call, types);
        call
    }

    /// Each `#[cfg(..)]` of a `cfg_if!`. They are not above the code that they are about, because
    /// that can be several definitions, and one after an `else` needs the opposite.
    fn conditions_in(&mut self, group: Node) -> Vec<NodeId> {
        let start = self.span(group).start;
        // Only the conditions are left, at the same place, so all of them are parsed at once.
        let mut only = vec![b' '; self.text(group).len()];
        let mut cursor = group.walk();
        let parts: Vec<Node> = group.children(&mut cursor).collect();
        for pair in parts.windows(2) {
            let [sign, list] = [pair[0], pair[1]].map(|part| self.text(part));
            if sign == "#" && list.starts_with('[') {
                let from = (self.span(pair[0]).start - start) as usize;
                let to = (self.span(pair[1]).end - start) as usize;
                only[from..to].copy_from_slice(&self.text(group).as_bytes()[from..to]);
            }
        }
        let only = String::from_utf8(only).unwrap_or_default();
        let Some(parsed) = self.parser.parse_as_written(&only) else {
            return Vec::new();
        };
        let shift = std::mem::replace(&mut self.shift, i64::from(start));
        let all = children(parsed.root_node()).into_iter();
        let found = self.all(all.filter(|n| n.kind() == "attribute_item").collect());
        self.shift = shift;
        found
    }

    pub fn attribute(&mut self, item: Node) -> NodeId {
        let attribute = child(item, "attribute").unwrap_or(item);
        let mut args = Vec::new();
        if let Some(value) = attribute.child_by_field_name("value") {
            args.push(self.any(value));
        }
        let Some(&path) = children(attribute).first() else {
            return self.missing(item);
        };
        if let Some(body) = attribute.child_by_field_name("arguments") {
            args.extend(self.settings(self.span(path), body).0);
        }
        let paths: Vec<NodeId> = match self.text(path) {
            // For `mod a { .. }` it is the folder for the modules in it.
            "path" if !is_before_a_body(item) => args.clone(),
            // `cfg_attr(unix, path = "unix.rs")`
            "cfg_attr" => args
                .iter()
                .filter_map(|&arg| self.given_path(arg))
                .collect(),
            _ => Vec::new(),
        };
        if !paths.is_empty() {
            self.note_other_file(item, &paths);
        }
        let path = self.any(path);
        self.add(item, Kind::Attribute { path, args })
    }

    /// Reads what is in the brackets of an attribute, or of `cfg!(..)`.
    fn settings(&mut self, name: Span, body: Node) -> (Vec<NodeId>, bool) {
        let outer = std::mem::replace(&mut self.is_in_settings, true);
        let read = self.macro_body(name, body);
        self.is_in_settings = outer;
        read
    }

    /// The `"a.rs"` in `path = "a.rs"`.
    fn given_path(&self, arg: NodeId) -> Option<NodeId> {
        match self.out.kind(arg) {
            Kind::Named { name, value } if self.source(*name) == "path" => Some(*value),
            _ => None,
        }
    }

    /// `include!("code.txt")` loads code from a file we do not scan. So may
    /// anything that is not simply the name of a `.rs` file.
    fn note_other_file(&mut self, node: Node, paths: &[NodeId]) {
        let is_rust = |path: &NodeId| {
            let text = self.source(self.out.span(*path));
            *self.out.kind(*path) == Kind::Literal(Literal::Text)
                && text.trim_end_matches(['"', '#']).ends_with(".rs")
        };
        if !paths.iter().all(is_rust) {
            self.out.mark_unread(Unread {
                span: self.span(node),
                why: Why::OtherFile,
            });
        }
    }

    /// Reads what each rule of a `macro_rules!` turns into. `$x` stands for
    /// something else each time, so this finds less than in normal code.
    pub fn macro_rules(&mut self, node: Node) -> NodeId {
        let name = node.child_by_field_name("name").unwrap_or(node);
        let mut bodies = Vec::new();
        for rule in children(node)
            .into_iter()
            .filter(|n| n.kind() == "macro_rule")
        {
            let Some(body) = rule.child_by_field_name("right") else {
                continue;
            };
            let unread_before = self.out.unread_count();
            let calls_an_input = calls_an_input(self.source(self.span(body)));
            let (body, was_read) = self.macro_body(self.span(name), body);
            bodies.extend(body);
            // One note for all of the rule is enough.
            if !was_read || calls_an_input || self.out.unread_count() > unread_before {
                self.out.forget_unread(unread_before);
                self.out.mark_unread(Unread {
                    span: self.span(rule),
                    why: Why::Macro(self.span(name)),
                });
            }
        }
        let kind = crate::translate::other(node, bodies);
        self.add(node, kind)
    }

    /// Reads what is between the brackets of a macro. Also says if that worked,
    /// because broken code still gives the parts that could be read.
    fn macro_body(&mut self, name: Span, group: Node) -> (Vec<NodeId>, bool) {
        let brackets = self.span(group);
        // Broken code may have no closing bracket.
        let body = self.source(brackets).get(1..).unwrap_or_default();
        let body = body.strip_suffix([')', ']', '}']).unwrap_or(body);
        let start = brackets.start + 1;
        if body.trim().is_empty() {
            return (Vec::new(), true);
        }
        // Every level is parsed again, and the parsed code takes a lot of
        // memory.
        let max_open = self.text.len() * MAX_COPIES + 64 * 1024;
        if self.macro_level == MAX_LEVELS || self.open + body.len() > max_open {
            return (Vec::new(), false);
        }

        let is_select = |name: &str| name.ends_with("select") || name.ends_with("select_biased");
        if is_select(self.source(name))
            && let Some(branches) = self.select(group)
        {
            return (branches, true);
        }
        let changed = match self.source(name) {
            name if is_cfg_if(name) => self.without_conditions(group, body),
            // In `derive_where(Debug; T)`, the types at the end are no Rust.
            name if name.ends_with("derive_where") => body
                .split_once(';')
                .map(|(names, types)| format!("{names}{}", " ".repeat(types.len() + 1))),
            _ => self.without_marks(group, body),
        };
        let body = changed.as_deref().unwrap_or(body);
        let with_names = names_for_inputs(body);
        let with_brackets = with_names
            .as_deref()
            .and_then(|names| brackets_for_inputs(body, names));
        let is_matches = self.source(name).ends_with("matches");
        let as_match = if is_matches { pattern_test(body) } else { None };
        // `vec![0; 3]` is a list, and also fine as two lines of code.
        let is_list = self.source(name).ends_with("vec");
        let attempts = [
            as_match,
            Some(("m(", body.to_owned(), ");")),
            is_list.then(|| ("[", body.to_owned(), "];")),
            Some(("{", body.to_owned(), "}")),
            with_names.clone().map(|body| ("m(", body, ");")),
            with_names.clone().map(|body| ("{", body, "}")),
            with_brackets.clone().map(|body| ("m(", body, ");")),
            with_brackets.map(|body| ("{", body, "}")),
        ];
        let mut best: Option<(Parsed, i64)> = None;
        for (before, body, after) in attempts.into_iter().flatten() {
            let Some(parsed) = self.parser.parse(&format!("{before}{body}{after}")) else {
                break;
            };
            let is_good = !parsed.root_node().has_error();
            if is_good || best.is_none() {
                best = Some((parsed, i64::from(start) - before.len() as i64));
            }
            if is_good {
                break;
            }
        }
        if best
            .as_ref()
            .is_some_and(|(p, _)| p.root_node().has_error())
            && let Some(lists) = self.objects_as_lists(group, body)
            && let Some(parsed) = self.parser.parse(&format!("m({lists});"))
            && !parsed.root_node().has_error()
        {
            best = Some((parsed, i64::from(start) - 2));
        }
        let mut is_whole = true;
        if best
            .as_ref()
            .is_some_and(|(p, _)| p.root_node().has_error())
            && let Some((lists, is_sure)) = self.pairs_as_list(group, body)
            && let Some(parsed) = self.parser.parse(&format!("m({lists});"))
            && !parsed.root_node().has_error()
        {
            best = Some((parsed, i64::from(start) - 2));
            is_whole = is_sure;
        }
        let place = start as usize..start as usize + body.len();
        let is_broken = |(parsed, _): &(Parsed, i64)| parsed.root_node().has_error();
        if best.as_ref().is_none_or(is_broken)
            && let Some(args) = self.blocks_apart(group, body, &place)
        {
            return (args, false);
        }
        let Some((parsed, shift)) = best else {
            return (Vec::new(), false);
        };
        let is_log = writes_a_log(self.source(name));
        let args = self.macro_part(parsed.root_node(), shift, place, is_log);
        (args, is_whole && !parsed.root_node().has_error())
    }

    /// Reads each block in `run! { db: sqlite { a() } mysql { b() } }` by itself, because the
    /// words around them are no Rust. Gives `None` if there is no such block.
    fn blocks_apart(
        &mut self,
        group: Node,
        body: &str,
        place: &Range<usize>,
    ) -> Option<Vec<NodeId>> {
        /// Code after one of these needs what is before it, as in `|name| { run(name) }`.
        const OPENERS: &[&str] = &[
            "enum", "fn", "for", "if", "impl", "let", "loop", "match", "mod", "struct", "trait",
            "union", "unsafe", "while", "|",
        ];
        /// Each one takes a parser of its own and much memory. The macro is listed as not
        /// fully read in any case.
        const MAX_BLOCKS: usize = 1_000;

        let mut cursor = group.walk();
        let all: Vec<Node> = group.children(&mut cursor).collect();
        let parts = all.get(1..all.len().checked_sub(1)?)?;
        let mut around = body.as_bytes().to_vec();
        let mut blocks = Vec::new();
        let mut is_apart = true;
        for part in parts {
            let text = self.text(*part);
            if !text.starts_with('{') {
                is_apart &= !OPENERS.contains(&text);
                continue;
            }
            let span = self.span(*part);
            let is_after_words = std::mem::replace(&mut is_apart, true);
            if !is_after_words || blocks.len() >= MAX_BLOCKS {
                continue;
            }
            let Some(parsed) = self.parser.parse(text) else {
                continue;
            };
            if parsed.root_node().has_error() {
                continue;
            }
            let from = (span.start as usize).checked_sub(place.start)?;
            around
                .get_mut(from..span.end as usize - place.start)?
                .fill(b' ');
            blocks.push((parsed, span));
        }
        if blocks.is_empty() {
            return None;
        }
        let around = String::from_utf8(around).ok()?;
        let mut args = Vec::new();
        if let Some(parsed) = self.parser.parse(&format!("m({around});")) {
            let shift = place.start as i64 - 2;
            args = self.macro_part(parsed.root_node(), shift, place.clone(), false);
        }
        for (parsed, span) in blocks {
            let place = span.start as usize..span.end as usize;
            let shift = i64::from(span.start);
            args.extend(self.macro_part(parsed.root_node(), shift, place, false));
        }
        Some(args)
    }

    /// Translates some code of a macro that was parsed again. `place` is where it is in
    /// the file, and `shift` how far away that is. For `is_log`, see
    /// [`Translator::macro_args`].
    pub fn macro_part(
        &mut self,
        root: Node,
        shift: i64,
        place: Range<usize>,
        is_log: bool,
    ) -> Vec<NodeId> {
        let size = place.len();
        let outer = std::mem::replace(&mut self.shift, shift);
        let window = std::mem::replace(&mut self.window, place);
        self.macro_level += 1;
        self.open += size;
        let args = self.macro_args(root, is_log);
        self.open -= size;
        self.macro_level -= 1;
        self.window = window;
        self.shift = outer;
        args
    }

    fn type_alone(&mut self, ty: &TypeAlone) -> Option<NodeId> {
        let node = ty.node()?;
        let outer = std::mem::replace(&mut self.shift, ty.shift());
        let window = std::mem::replace(&mut self.window, ty.place.clone());
        let ty = self.any(node);
        self.window = window;
        self.shift = outer;
        Some(ty)
    }

    /// `if #[cfg(unix)] { a() } else { b() }` is no Rust. Turns it into `if c { a() } ..`,
    /// or outside a function into the two parts after each other, because those are
    /// definitions. Every letter keeps its place.
    fn without_conditions(&self, group: Node, body: &str) -> Option<String> {
        let start = self.span(group).start as usize + 1;
        let around = std::iter::successors(group.parent(), Node::parent);
        let is_in_function = around.into_iter().any(|node| node.kind() == "block");
        let mut plain = body.as_bytes().to_vec();
        let mut cursor = group.walk();
        let all: Vec<Node> = group.children(&mut cursor).collect();
        let parts = all.get(1..all.len().checked_sub(1)?)?;
        for part in parts.iter().filter(|part| !is_comment(**part)) {
            let span = self.span(*part);
            let from = (span.start as usize).checked_sub(start)?;
            let place = plain.get_mut(from..span.end as usize - start)?;
            let is_code = self.text(*part).starts_with('{');
            match (is_in_function, part.kind()) {
                (true, "#") => place.fill(b'c'),
                (true, _) if self.text(*part).starts_with('[') => place.fill(b' '),
                (true, _) => {}
                (false, _) if is_code => {
                    let end = place.len() - 1;
                    place[0] = b' ';
                    place[end] = b' ';
                }
                (false, _) => place.fill(b' '),
            }
        }
        String::from_utf8(plain).ok()
    }

    /// In `warn!(?error, id = %user.id, "text")`, the `?` and `%` only say how to
    /// print a value. Puts spaces there, so every letter keeps its place. Gives
    /// `None` if there are none.
    fn without_marks(&self, group: Node, body: &str) -> Option<String> {
        if !body.contains(['?', '%']) {
            return None;
        }
        let start = self.span(group).start as usize + 1;
        let mut cursor = group.walk();
        let all: Vec<Node> = group.children(&mut cursor).collect();
        let parts = all.get(1..)?.iter().copied();
        let parts: Vec<Node> = parts.filter(|part| !is_comment(*part)).collect();
        let mut without = body.as_bytes().to_vec();
        for entry in entries(&parts) {
            // At the start, or after `name =`.
            let value = entry.iter().position(|part| part.kind() == "=");
            let mark = entry.get(value.map_or(0, |equals| equals + 1));
            let mark = mark.filter(|mark| matches!(mark.kind(), "?" | "%"));
            let place = mark.and_then(|mark| (self.span(*mark).start as usize).checked_sub(start));
            if let Some(letter) = place.and_then(|place| without.get_mut(place)) {
                *letter = b' ';
            }
        }
        String::from_utf8(without).ok().filter(|new| new != body)
    }

    /// Turns the objects in `{ "a": [{ "b": x }] }` into lists, which are normal
    /// Rust: `[ "a", [[ "b", x ]] ]`. Every letter keeps its place. Gives `None`
    /// if there are no objects in it.
    fn objects_as_lists(&self, group: Node, body: &str) -> Option<String> {
        let start = self.span(group).start as usize + 1;
        let mut lists = body.as_bytes().to_vec();
        let mut change = |node: Node, from: u8, to: u8| {
            let place = (self.span(node).start as usize).checked_sub(start);
            if let Some(letter) = place.and_then(|place| lists.get_mut(place))
                && *letter == from
            {
                *letter = to;
            }
        };
        let mut found = false;
        // Not a function that calls itself, because code can be nested deeply.
        let mut groups = vec![group];
        while let Some(inner) = groups.pop() {
            let mut cursor = inner.walk();
            let all: Vec<Node> = inner.children(&mut cursor).collect();
            let [open, parts @ .., close] = &all[..] else {
                continue;
            };
            let parts: Vec<Node> = parts.iter().copied().filter(|p| !is_comment(*p)).collect();
            let entries = entries(&parts);
            // A block such as `{ let a: u8 = 1; a }` is not an object.
            let is_object = open.kind() != "["
                && entries
                    .iter()
                    .any(|entry| self.key_and_value(entry).is_some())
                && parts.iter().all(|part| part.kind() != ";");
            if is_object {
                found = true;
                if inner != group {
                    change(*open, b'{', b'[');
                    change(*close, b'}', b']');
                }
            } else if open.kind() == "{" && inner != group {
                continue;
            }
            for entry in entries {
                let mut value = entry;
                if is_object && let Some((colon, rest)) = self.key_and_value(entry) {
                    change(colon, b':', b',');
                    value = rest;
                }
                if let [only] = value
                    && only.kind() == "token_tree"
                    && !self.text(*only).starts_with('(')
                {
                    groups.push(*only);
                }
            }
        }
        String::from_utf8(lists).ok().filter(|_| found)
    }

    /// Turns `"a" => x, "b" => y` into a list, `"a" , x, "b" , y`, and `id -> Integer` as well.
    /// Every letter keeps its place. Gives `None` if there are no arrows between the parts.
    ///
    /// Also says if both sides are values. `row => row.len()` can give a name to something else,
    /// and only the macro knows that.
    fn pairs_as_list(&self, group: Node, body: &str) -> Option<(String, bool)> {
        let start = self.span(group).start as usize + 1;
        let mut cursor = group.walk();
        let all: Vec<Node> = group.children(&mut cursor).collect();
        let parts = all.get(1..)?.iter().copied();
        let parts: Vec<Node> = parts.filter(|part| !is_comment(*part)).collect();
        let mut list = body.as_bytes().to_vec();
        let mut are_values = true;
        for entry in entries(&parts) {
            let Some(arrow) = entry.iter().position(|p| matches!(p.kind(), "=>" | "->")) else {
                continue;
            };
            are_values &= entry[arrow].kind() == "=>" && self.is_surely_value(&entry[..arrow]);
            let place = (self.span(entry[arrow]).start as usize).checked_sub(start)?;
            list.get_mut(place..place + 2)?.copy_from_slice(b", ");
        }
        let list = String::from_utf8(list).ok().filter(|new| new != body)?;
        Some((list, are_values))
    }

    /// Whether some loose words are a value or a constant, and no pattern with a new name.
    fn is_surely_value(&self, words: &[Node]) -> bool {
        let is_literal = |word: &Node| word.kind().ends_with("_literal");
        // In `x if x.is_new()`, the first one is a new name.
        let is_in_path = |word: &Node| match word.kind() {
            "identifier" => self.text(*word) != "if",
            kind => matches!(kind, "::" | "crate" | "self"),
        };
        let is_in_chain =
            |word: &Node| is_in_path(word) || matches!(word.kind(), "." | "token_tree");
        let is_constant = |word: &Node| self.text(*word).starts_with(char::is_uppercase);
        // No pattern has a `.` in it.
        let is_chain = words.iter().any(|word| word.kind() == ".");
        matches!(words, [only] if is_literal(only))
            || is_chain
                && words
                    .iter()
                    .all(|word| is_in_chain(word) || is_literal(word))
            || words.iter().all(is_in_path) && words.last().is_some_and(is_constant)
    }

    /// Splits an entry such as `"a": x` into its colon and its value. `None` for
    /// anything that could mean something else, such as `a: u8 = 1`.
    fn key_and_value<'e, 't>(&self, entry: &'e [Node<'t>]) -> Option<(Node<'t>, &'e [Node<'t>])> {
        let [key, colon, value @ ..] = entry else {
            return None;
        };
        let is_key = match key.kind() {
            // As a value, `yield` would leave the function.
            "identifier" => self.text(*key) != "yield",
            // `(key)`
            "token_tree" => self.text(*key).starts_with('('),
            kind => kind.ends_with("_literal") || kind == "metavariable",
        };
        let is_entry = is_key && colon.kind() == ":" && value.iter().all(|p| p.kind() != "=");
        is_entry.then_some((*colon, value))
    }

    /// With `is_log`, `file.path = x` has a label too, and changes no `file`. Then the ones at the
    /// start can also be written as `target: "audit"`.
    fn macro_args(&mut self, root: Node, is_log: bool) -> Vec<NodeId> {
        let statement = root.named_child(0);
        let whole = match statement {
            Some(only) if root.named_child_count() == 1 => {
                match only.kind() == "expression_statement" {
                    true => only.named_child(0),
                    false => Some(only),
                }
            }
            _ => None,
        };
        let Some(whole) = whole else {
            return self.list(children(root));
        };
        let Some(args) = whole.child_by_field_name("arguments") else {
            return vec![self.any(whole)];
        };
        let mut result = Vec::new();
        let mut args = children(args).into_iter().peekable();
        while is_log
            && let Some(&label) = args.peek()
            && matches!(self.text(label), "logger" | "name" | "parent" | "target")
        {
            args.next();
            let before = self.span(label);
            let value = args.next_if(|&value| {
                let between = before.end as usize..self.span(value).start as usize;
                let between = self.text.get(between).unwrap_or_default();
                between.trim_start().starts_with(':')
            });
            let Some(value) = value else {
                result.push(self.any(label));
                break;
            };
            let value = self.any(value);
            let named = Kind::Named {
                name: before,
                value,
            };
            let end = self.out.span(value).end;
            result.push(self.out.add(named, Span { end, ..before }));
        }
        for arg in args {
            // In `println!("{x}", x = 5)`, the `x =` is only a label.
            let label = arg.child_by_field_name("left").filter(|left| {
                let is_label =
                    left.kind() == "identifier" || is_log && left.kind() == "field_expression";
                arg.kind() == "assignment_expression" && is_label
            });
            result.push(match (label, arg.child_by_field_name("right")) {
                (Some(label), Some(value)) => {
                    let value = self.any(value);
                    let name = self.span(label);
                    self.add(arg, Kind::Named { name, value })
                }
                _ => self.any(arg),
            });
        }
        result
    }

    /// Adds the variables in a text such as `"hello {name}"`. Only the first
    /// text can be a format string.
    fn add_names_in_text(&mut self, macro_name: &str, args: &mut Vec<NodeId>) {
        let is_text = |arg: &&NodeId| *self.out.kind(**arg) == Kind::Literal(Literal::Text);
        // In `error!(target: "a", "{x}")`, the first text belongs to a name.
        let is_value = |arg: &&NodeId| {
            let before = self.text[..self.out.span(**arg).start as usize].trim_end();
            before.ends_with(':') && !before.ends_with("::")
        };
        // In `assert_eq!(a, "b", "{c}")`, the first two are compared.
        let compared = match macro_name.contains("assert") {
            true if macro_name.ends_with("_eq") || macro_name.ends_with("_ne") => 2,
            true => 1,
            false => 0,
        };
        let mut texts = args.iter().enumerate().skip(compared);
        let is_format = |(_, arg): &(usize, &NodeId)| is_text(arg) && !is_value(arg);
        let Some((number, &format)) = texts.find(is_format) else {
            return;
        };
        let span = self.out.span(format);
        // What is before the text is not for it, as in `info!(target: "a", "{target}")`.
        let labels: Vec<&str> = args[number..]
            .iter()
            .filter_map(|&arg| match self.out.kind(arg) {
                Kind::Named { name, .. } => Some(self.source(*name)),
                _ => None,
            })
            .collect();
        for name in names_in_text(self.source(span)) {
            if labels.contains(&name.1) {
                continue;
            }
            let start = span.start + name.0 as u32;
            let span = Span {
                start,
                end: start + name.1.len() as u32,
            };
            let path = Kind::Path {
                segments: vec![span],
                types: Vec::new(),
            };
            args.push(self.out.add(path, span));
        }
    }
}

/// Whether a macro is one of `tracing`, such as `info!` or `debug_span!`.
fn writes_a_log(name: &str) -> bool {
    let last = name.rsplit("::").next().unwrap_or(name).trim();
    let level = last.strip_suffix("_span").unwrap_or(last);
    let level = level.strip_suffix("_enabled").unwrap_or(level);
    matches!(
        level,
        "debug" | "enabled" | "error" | "event" | "info" | "log" | "span" | "trace" | "warn"
    )
}

/// Splits what is in the brackets of a macro at its commas. The ones in
/// `|a: u8, b: u8|` do not count.
fn entries<'e, 't>(parts: &'e [Node<'t>]) -> Vec<&'e [Node<'t>]> {
    let mut is_in_params = false;
    let is_comma = |part: &Node| {
        is_in_params ^= part.kind() == "|";
        part.kind() == "," && !is_in_params
    };
    parts.split(is_comma).collect()
}

/// Turns `x, Some(_) if y` into a `match`, which has the same meaning. The comma
/// becomes a bracket, so every other letter keeps its place.
fn pattern_test(body: &str) -> Option<(&'static str, String, &'static str)> {
    let mut depth = 0;
    let comma = body.char_indices().find(|&(_, letter)| {
        match letter {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        letter == ',' && depth == 0
    })?;
    let mut body = body.trim_end().trim_end_matches(',').to_owned();
    if comma.0 >= body.len() {
        return None;
    }
    body.replace_range(comma.0..=comma.0, "{");
    Some(("match ", body, " => {} }"))
}

/// Whether a `macro_rules` calls or defines something with a name that it gets, as in
/// `$run(x)` or `impl $trait for T`. Then nobody can see here what that is.
fn calls_an_input(body: &str) -> bool {
    body.match_indices('$').any(|(dollar, _)| {
        let rest = &body[dollar + 1..];
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'));
        let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
        let after = after.trim_start();
        let word_before = body[..dollar].split_whitespace().next_back();
        // `fn $name()` makes a function, and calls none.
        !matches!(name, "" | "crate")
            && word_before != Some("fn")
            && (after.starts_with('(') || after.starts_with("!(") || after.starts_with("::"))
            || word_before == Some("impl") && after.starts_with("for ")
    })
}

/// In a `macro_rules`, `let $x = 1` is only fine for us as `let _x = 1`, and
/// `$( run($x); )*` as `run(_x);`. Every letter keeps its place. `None` if there is nothing
/// like that.
///
/// The `$vis` in `$vis fn load()` is no name, so that one is left out.
fn names_for_inputs(body: &str) -> Option<String> {
    let is_input = |rest: &str| {
        rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && !rest.starts_with("crate")
    };
    let mut names = body.as_bytes().to_vec();
    for (dollar, _) in body.match_indices('$') {
        let rest = &body[dollar + 1..];
        if is_input(rest) {
            names[dollar] = b'_';
            if let Some(length) = visibility(rest) {
                names[dollar..=dollar + length].fill(b' ');
            }
        }
    }
    for (open, close, end) in repeated(body) {
        names[open - 1..=open].fill(b' ');
        for letter in &mut names[close..end] {
            // In `$( let $x = 1 );*`, the lines still need something between them.
            if *letter != b';' {
                *letter = b' ';
            }
        }
    }
    String::from_utf8(names).ok().filter(|new| new != body)
}

/// How long the name of an input is that can only stand for a `pub`, as in `$vis fn load()` and
/// `$vis $field: u8`. `rest` is the code after its `$`.
fn visibility(rest: &str) -> Option<usize> {
    let word = |text: &str| {
        let is_other = |c: char| !c.is_alphanumeric() && c != '_';
        text.find(is_other).unwrap_or(text.len())
    };
    let length = word(rest);
    let after = &rest[length..];
    let next = after.trim_start();
    if next.len() == after.len() {
        return None;
    }
    let is_item = matches!(
        &next[..word(next)],
        "async"
            | "const"
            | "enum"
            | "extern"
            | "fn"
            | "mod"
            | "static"
            | "struct"
            | "trait"
            | "type"
            | "union"
            | "unsafe"
            | "use"
    );
    let name = next.strip_prefix('$').unwrap_or(next);
    let after_name = name[word(name)..].trim_start();
    let is_field = word(name) > 0 && after_name.starts_with(':') && !after_name.starts_with("::");
    (is_item || is_field).then_some(length)
}

/// In a `macro_rules`, `$x` can be the brackets with everything in them, as in `Event $x` for
/// `Event { id: 1 }`. Without the brackets that is no Rust, so this puts empty ones there. What is
/// in them is read where somebody uses the macro. `names` is the same code from
/// [`names_for_inputs`]. `None` if there is nothing like that.
fn brackets_for_inputs(body: &str, names: &str) -> Option<String> {
    let is_part = |c: char| c.is_alphanumeric() || c == '_';
    let mut plain = names.as_bytes().to_vec();
    let mut found = false;
    for (dollar, _) in body.match_indices('$') {
        let input = &body[dollar + 1..];
        let length = input.find(|c: char| !is_part(c)).unwrap_or(input.len());
        let before = body[..dollar].trim_end();
        let word = &before[before.trim_end_matches(is_part).len()..];
        // Keywords such as `return` have small letters.
        let is_type = before.len() < dollar && word.starts_with(char::is_uppercase);
        if is_type && length > 0 && &input[..length] != "crate" {
            plain[dollar..dollar + length].fill(b' ');
            plain[dollar] = b'{';
            plain[dollar + length] = b'}';
            found = true;
        }
    }
    // A name can have letters that take several bytes. All of them are gone now.
    String::from_utf8(plain).ok().filter(|_| found)
}

/// The places of the brackets in each `$( .. ),*`, and where it ends.
fn repeated(body: &str) -> Vec<(usize, usize, usize)> {
    let mut found = Vec::new();
    let mut opened = Vec::new();
    for (at, letter) in body.char_indices() {
        match letter {
            '(' => opened.push(at),
            ')' => {
                let open = opened.pop().filter(|&open| body[..open].ends_with('$'));
                let end = open.and_then(|_| end_of_repeated(body, at + 1));
                found.extend(open.zip(end).map(|(open, end)| (open, at, end)));
            }
            _ => {}
        }
    }
    found
}

/// Where the sign ends that says how often something is repeated. Between two rounds there
/// can be another one, such as `,` or `=>`.
fn end_of_repeated(body: &str, from: usize) -> Option<usize> {
    let rest = &body[from..];
    let mut letters = rest.char_indices().take(5);
    let is_between = |letter: char| !letter.is_alphanumeric() && !"()[]{}$_".contains(letter);
    let (end, _) = letters.find(|&(_, letter)| !is_between(letter) || "*+?".contains(letter))?;
    rest[end..]
        .starts_with(['*', '+', '?'])
        .then_some(from + end + 1)
}

/// Finds `name` in `{name}` and `{name:?}`, and `width` in `{:width$}`.
/// Each comes with its place in the text.
fn names_in_text(text: &str) -> Vec<(usize, &str)> {
    let mut names = Vec::new();
    for hole in holes(text) {
        let inside = &text[hole.clone()];
        let (name, style) = inside.split_once(':').unwrap_or((inside, ""));
        if is_name(name) {
            names.push((hole.start, name));
        }
        let style_start = hole.end - style.len();
        for (dollar, _) in style.match_indices('$') {
            let before = &style[..dollar];
            let is_part = |c: char| c.is_alphanumeric() || c == '_';
            let start = before.trim_end_matches(is_part).len();
            // The zero in `{:0width$}` is not part of the name.
            let digits = |c: char| c.is_ascii_digit();
            let start = before.len() - before[start..].trim_start_matches(digits).len();
            if is_name(&before[start..]) {
                names.push((style_start + start, &before[start..]));
            }
        }
    }
    names
}

pub fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Whether an attribute belongs to a module with its code in the same file.
fn is_before_a_body(attribute: Node) -> bool {
    let next = std::iter::successors(attribute.next_named_sibling(), Node::next_named_sibling);
    let mut others = next.filter(|n| n.kind() != "attribute_item" && !is_comment(*n));
    others
        .next()
        .is_some_and(|item| item.kind() == "mod_item" && item.child_by_field_name("body").is_some())
}
