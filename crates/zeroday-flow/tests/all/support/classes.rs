//! A small language with classes, made up for these tests. It looks like Java, and has its own reader
//! and its own core steps.
//!
//! Some things are not as in Java. A method writes down its `this` as an input, and the type of a yes
//! or no is `bool`, because the engine does not know the other ones yet. To keep the reader small,
//! names have `::`, and `new User::User(name)` says the name of the constructor.

use std::collections::HashSet;

use zeroday_ast::steps::{
    BlockId, Body, BodyBuilder, Callee, Const, EndKind, Is, Language, Mark, Part, Reader, Shape,
    Spot, StepKind, Test, Var,
};
use zeroday_ast::{ExitKind, File, Kind, Literal, NodeId, Place, Project, Span, Tree, TreeBuilder};

/// The language.
#[derive(Debug)]
pub struct Classes;

/// Types of values that nobody can change. All others are objects.
const PLAIN: &[&str] = &["String", "bool"];

/// Reads the code of a file into a tree.
pub fn read(text: &str) -> Tree {
    let mut reader = ClassReader {
        tree: TreeBuilder::new(&Classes),
        text: text.to_owned(),
        words: words(text),
        at: 0,
        changed: HashSet::new(),
    };
    for word in &reader.words {
        reader.tree.token(*word);
    }
    reader.find_changed();
    reader.file()
}

/// The words, signs and texts of some code.
fn words(text: &str) -> Vec<Span> {
    let mut words = Vec::new();
    let mut start = 0;
    while let Some(first) = text[start..].chars().next() {
        let rest = &text[start..];
        let is_in_word = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | ':');
        let length = match first {
            '"' => rest[1..].find('"').expect("a text ends") + 2,
            _ if is_in_word(first) => rest
                .find(|letter| !is_in_word(letter))
                .unwrap_or(rest.len()),
            _ if rest.starts_with("->") => 2,
            _ => 1,
        };
        if !first.is_whitespace() {
            words.push(Span {
                start: start as u32,
                end: (start + length) as u32,
            });
        }
        start += length;
    }
    words
}

struct ClassReader {
    tree: TreeBuilder,
    text: String,
    words: Vec<Span>,
    /// The number of the next word.
    at: usize,
    /// Variables that get another value later.
    changed: HashSet<String>,
}

impl ClassReader {
    fn of(&self, span: Span) -> &str {
        &self.text[span.start as usize..span.end as usize]
    }

    /// The word after this many others. Empty after the last one.
    fn word(&self, after: usize) -> &str {
        let word = self.words.get(self.at + after);
        word.map_or("", |&word| self.of(word))
    }

    fn next(&mut self) -> Span {
        self.at += 1;
        self.words[self.at - 1]
    }

    /// Goes on if this is the next word.
    fn has(&mut self, word: &str) -> bool {
        let is_next = self.word(0) == word;
        self.at += usize::from(is_next);
        is_next
    }

    fn needs(&mut self, word: &str) {
        assert!(self.has(word), "{word} and not {}", self.word(0));
    }

    fn start(&self) -> u32 {
        self.words[self.at].start
    }

    /// Adds some code, from there to the last word.
    fn add(&mut self, start: u32, kind: Kind) -> NodeId {
        let end = self.words[self.at - 1].end;
        self.tree.add(kind, Span { start, end })
    }

    /// In `name = other;`, there is no type in front.
    fn find_changed(&mut self) {
        let names = self.words.windows(3).filter(|words| {
            matches!(self.of(words[0]), ";" | "{" | "}") && self.of(words[2]) == "="
        });
        self.changed = names.map(|words| self.of(words[1]).to_owned()).collect();
    }

    fn file(mut self) -> Tree {
        let mut items = Vec::new();
        while self.at < self.words.len() {
            self.class(&mut items);
        }
        let end = self.text.len() as u32;
        let file = self.tree.add(Kind::File { items }, Span { start: 0, end });
        self.tree.finish(file, self.text)
    }

    /// A class is a type with its fields, and its methods next to it.
    fn class(&mut self, items: &mut Vec<NodeId>) {
        let start = self.start();
        self.needs("class");
        let name = self.next();
        let (segments, types) = (vec![name], Vec::new());
        let target = self.tree.add(Kind::NamedType { segments, types }, name);
        self.needs("{");
        let (mut parts, mut methods) = (Vec::new(), Vec::new());
        while !self.has("}") {
            match self.word(2) {
                ";" => parts.push(self.field()),
                _ => methods.push(self.method()),
            }
        }
        items.push(self.add(start, Kind::TypeDef { name, parts }));
        let methods = Kind::Impl {
            target,
            interface: None,
            items: methods,
        };
        items.push(self.add(start, methods));
    }

    fn field(&mut self) -> NodeId {
        let start = self.start();
        let (ty, name) = (self.ty(), Some(self.next()));
        self.needs(";");
        self.add(start, Kind::FieldDef { name, ty })
    }

    fn method(&mut self) -> NodeId {
        let start = self.start();
        let result = match self.has("void") {
            true => None,
            false => Some(self.ty()),
        };
        let name = self.next();
        self.needs("(");
        let mut params = Vec::new();
        while !self.has(")") {
            params.push(self.input());
            self.has(",");
        }
        let body = Some(self.block());
        let method = Kind::Function {
            name,
            params,
            result,
            body,
        };
        self.add(start, method)
    }

    /// The type comes before the name.
    fn input(&mut self) -> NodeId {
        let start = self.start();
        let mutable = !PLAIN.contains(&self.word(0));
        let ty = Some(self.ty());
        let pattern = self.variable();
        let input = Kind::Param {
            pattern,
            ty,
            mutable,
        };
        self.add(start, input)
    }

    fn ty(&mut self) -> NodeId {
        let name = self.next();
        let (segments, types) = (vec![name], Vec::new());
        self.tree.add(Kind::NamedType { segments, types }, name)
    }

    fn variable(&mut self) -> NodeId {
        let name = self.next();
        let binding = Kind::Binding {
            name,
            mutable: self.changed.contains(self.of(name)),
            inner: None,
        };
        self.tree.add(binding, name)
    }

    fn block(&mut self) -> NodeId {
        let start = self.start();
        self.needs("{");
        let mut body = Vec::new();
        while !self.has("}") {
            body.push(self.statement());
        }
        let block = Kind::Block {
            label: None,
            body,
            value: None,
        };
        self.add(start, block)
    }

    fn statement(&mut self) -> NodeId {
        let start = self.start();
        if self.has("if") {
            self.needs("(");
            let condition = self.value();
            self.needs(")");
            let (then, otherwise) = (self.block(), None);
            let choice = Kind::If {
                condition,
                then,
                otherwise,
            };
            return self.add(start, choice);
        }
        if self.has("try") {
            let first = self.block();
            self.needs("finally");
            let children = vec![first, self.block()];
            return self.add(
                start,
                Kind::Other {
                    name: "try",
                    children,
                },
            );
        }
        let kind = if self.has("return") {
            let value = Some(self.value());
            Kind::Return { value }
        } else if self.has("throw") {
            let children = vec![self.value()];
            Kind::Other {
                name: "throw",
                children,
            }
        } else if self.word(2) == "=" && self.word(1) != "." {
            let (ty, pattern) = (Some(self.ty()), self.variable());
            self.needs("=");
            Kind::Let {
                pattern,
                ty,
                value: Some(self.value()),
                otherwise: None,
            }
        } else {
            let target = self.value();
            if self.has(";") {
                return target;
            }
            self.needs("=");
            let value = self.value();
            Kind::Assign {
                target,
                op: None,
                value,
            }
        };
        let statement = self.add(start, kind);
        self.needs(";");
        statement
    }

    /// Some code with a value, such as `new User(name)` or `user.list.forEach(n -> save(n))`.
    fn value(&mut self) -> NodeId {
        let start = self.start();
        if self.word(1) == "->" {
            let (pattern, ty) = (self.variable(), None);
            let input = Kind::Param {
                pattern,
                ty,
                mutable: false,
            };
            let params = vec![self.add(start, input)];
            self.needs("->");
            let body = self.value();
            let closure = Kind::Closure {
                params,
                result: None,
                body,
            };
            return self.add(start, closure);
        }
        // What `new User(name)` calls is the `User`.
        self.has("new");
        let mut value = self.name();
        loop {
            let kind = if self.has("(") {
                let (callee, args) = (value, self.args());
                Kind::Call { callee, args }
            } else if self.has(".") {
                let (of, name) = (value, self.next());
                match self.has("(") {
                    true => Kind::MethodCall {
                        receiver: of,
                        method: name,
                        types: Vec::new(),
                        args: self.args(),
                    },
                    false => Kind::Field { of, name },
                }
            } else {
                return value;
            };
            value = self.add(start, kind);
        }
    }

    fn args(&mut self) -> Vec<NodeId> {
        let mut args = Vec::new();
        while !self.has(")") {
            args.push(self.value());
            self.has(",");
        }
        args
    }

    /// `name`, `web::ask` or `"text"`.
    fn name(&mut self) -> NodeId {
        let span = self.next();
        if self.of(span).starts_with('"') {
            return self.tree.add(Kind::Literal(Literal::Text), span);
        }
        let mut start = span.start;
        let words = self.of(span).split("::").map(|word| {
            let end = start + word.len() as u32;
            let word = Span { start, end };
            start = end + 2;
            word
        });
        let (segments, types) = (words.collect(), Vec::new());
        self.tree.add(Kind::Path { segments, types }, span)
    }
}

impl Language for Classes {
    fn body(&self, project: &Project, root: Place, _: Reader) -> Option<Body> {
        let mut cutter = Cutter::new(project, root);
        let tree = cutter.tree;
        for (number, &input) in (0..).zip(tree.inputs(root.node)) {
            let to = cutter.named(tree.input(input)?.pattern)?;
            let (first, last) = (number, number);
            cutter
                .out
                .done_by(input, StepKind::Input { to, first, last });
        }
        let body = tree.body(root.node)?;
        // The code of a closure is a single value.
        let value = match tree.kind(body) {
            Kind::Block { .. } => {
                cutter.block(body);
                None
            }
            _ => Some(cutter.value(body)),
        };
        let how = Some(ExitKind::End);
        cutter.out.end(body, EndKind::Leave { how, value });
        Some(cutter.out.finish())
    }

    /// The `fits(name)` in `bool ok = fits(name); if (ok) { .. }`.
    fn question(&self, project: &Project, code: Place, _: Reader) -> Option<Body> {
        let mut cutter = Cutter::new(project, code);
        let blocks = cutter.ask(code.node);
        for (block, is) in blocks.into_iter().zip([true, false]) {
            cutter.out.resume(block);
            let to = cutter.out.var();
            let value = Const::Bool(is);
            cutter.out.made(code.node, StepKind::Const { to, value });
            let (how, value) = (Some(ExitKind::End), Some(to));
            cutter.out.end(code.node, EndKind::Leave { how, value });
        }
        Some(cutter.out.finish())
    }
}

/// Turns the code of one function into core steps.
struct Cutter<'a> {
    file: &'a File,
    tree: &'a Tree,
    out: BodyBuilder,
    /// What still has to run before the function ends, from the outside in.
    finally: Vec<NodeId>,
}

impl<'a> Cutter<'a> {
    fn new(project: &'a Project, root: Place) -> Self {
        let file = project.file(root.file);
        Cutter {
            file,
            tree: &file.tree,
            out: BodyBuilder::new(root.node),
            finally: Vec::new(),
        }
    }

    fn block(&mut self, block: NodeId) {
        let Kind::Block { body, .. } = self.tree.kind(block) else {
            panic!("only blocks have statements");
        };
        body.iter().for_each(|&one| self.statement(one));
        self.out.done(block);
    }

    fn statement(&mut self, code: NodeId) {
        match *self.tree.kind(code) {
            Kind::If {
                condition, then, ..
            } => self.choice(code, condition, then),
            Kind::Other {
                name: "try",
                ref children,
            } => {
                self.finally.push(children[1]);
                self.block(children[0]);
                self.finally.pop();
                self.block(children[1]);
                self.out.done(code);
            }
            Kind::Return { value } => {
                let value = value.map(|value| self.value(value));
                self.out.done(code);
                self.leave(code, ExitKind::Return, value);
            }
            Kind::Other {
                name: "throw",
                ref children,
            } => {
                let error = self.value(children[0]);
                let result = self.out.var();
                let parts = Box::new([(Part::Error, error)]);
                self.out.done_by(code, make(result, Shape::Result, parts));
                self.leave(code, ExitKind::Error, Some(result));
            }
            Kind::Let {
                pattern,
                value: Some(value),
                ..
            } => {
                let from = self.value(value).into();
                let to = self.named(pattern).expect("it is a new variable");
                self.out.done_by(pattern, StepKind::Copy { to, from });
                self.out.done(code);
            }
            Kind::Assign { target, value, .. } => {
                let from = self.value(value);
                let step = match self.named(target) {
                    Some(to) => StepKind::Copy {
                        to,
                        from: from.into(),
                    },
                    None => {
                        let at = self.spot(target).expect("it is a field");
                        StepKind::Replace { at, from }
                    }
                };
                self.out.done_by(code, step);
            }
            _ => {
                self.value(code);
            }
        }
    }

    fn choice(&mut self, code: NodeId, condition: NodeId, then: NodeId) {
        let [yes, no] = self.ask(condition);
        let after = self.out.block();
        self.out.resume(yes);
        self.block(then);
        self.out.goto(code, after);
        self.out.resume(no);
        self.out.goto(code, after);
        self.out.start(after);
        self.out.done(code);
    }

    /// The block for a yes and the one for a no.
    fn ask(&mut self, condition: NodeId) -> [BlockId; 2] {
        let on = self.value(condition);
        let [yes, no] = [(); 2].map(|()| self.out.block());
        let test = Some(Test { on, is: Is::True });
        let ways = vec![yes, no];
        self.out.end(condition, EndKind::Branch { test, ways });
        for (block, is) in [(yes, true), (no, false)] {
            self.out.start(block);
            let only_no_error = false;
            let answer = Mark::Answer { is, only_no_error };
            self.out.made(condition, StepKind::Mark(answer));
        }
        [yes, no]
    }

    /// Runs each `finally` around the code, and then leaves the function.
    fn leave(&mut self, code: NodeId, how: ExitKind, value: Option<Var>) {
        let all = self.finally.clone();
        while let Some(block) = self.finally.pop() {
            self.block(block);
        }
        self.finally = all;
        let how = Some(how);
        self.out.end(code, EndKind::Leave { how, value });
        let never = self.out.block();
        self.out.start(never);
    }

    fn value(&mut self, code: NodeId) -> Var {
        let (tree, to) = (self.tree, self.out.var());
        let kind = match *tree.kind(code) {
            Kind::Path { .. } | Kind::Field { .. } => match self.spot(code) {
                Some(from) if self.is_plain(code) => StepKind::Copy { to, from },
                // Both lead to the same object.
                Some(of) => StepKind::Ref {
                    to,
                    of,
                    is_mutable: true,
                },
                None => StepKind::Const {
                    to,
                    value: Const::Name(code),
                },
            },
            Kind::Literal(_) => StepKind::Const {
                to,
                value: Const::Text,
            },
            Kind::Closure { .. } => StepKind::Function {
                to,
                uses: Box::new([]),
            },
            Kind::Call { callee, ref args } if self.is_new(code) => {
                return self.new_object(code, callee, args);
            }
            _ => {
                let call = tree.call(code).expect("nothing else has a value");
                let callee = match *tree.kind(code) {
                    Kind::MethodCall { method, .. } => Callee::Method(method),
                    _ => Callee::Function(tree.name_node(code)),
                };
                let args = call.receiver.iter().chain(call.args);
                let args = args.map(|&arg| self.value(arg)).collect();
                StepKind::Call { to, callee, args }
            }
        };
        self.out.done_by(code, kind);
        self.out.has_value(code, to);
        to
    }

    /// Makes an empty object, and calls the constructor with it.
    fn new_object(&mut self, code: NodeId, class: NodeId, args: &[NodeId]) -> Var {
        let (object, to) = (self.out.var(), self.out.var());
        let step = make(object, Shape::Type(class), Box::new([]));
        self.out.made(code, step);
        let args = args.iter().map(|&arg| self.value(arg));
        let args: Vec<Var> = args.collect();
        let args = std::iter::once(object).chain(args).collect();
        let callee = Callee::Function(class);
        self.out.done_by(code, StepKind::Call { to, callee, args });
        self.out.has_value(code, object);
        object
    }

    fn is_new(&self, code: NodeId) -> bool {
        self.tree
            .text(self.tree.node(code).span)
            .starts_with("new ")
    }

    fn named(&mut self, code: NodeId) -> Option<Var> {
        let name = self.file.names.variable(code)?;
        Some(self.out.named(name))
    }

    /// The place that `user` or `user.name` stands for. `None` for the name of a class.
    fn spot(&mut self, code: NodeId) -> Option<Spot> {
        match *self.tree.kind(code) {
            Kind::Field { of, name } => Some(Spot::from(self.value(of)).part(Part::Field(name))),
            _ => self.named(code).map(Spot::from),
        }
    }

    /// Whether the type of a variable or a field says that nobody can change its value.
    fn is_plain(&self, code: NodeId) -> bool {
        let tree = self.tree;
        let ty = match *tree.kind(code) {
            Kind::Field { name, .. } => tree.nodes().find_map(|node| match *tree.kind(node) {
                Kind::FieldDef {
                    name: Some(other),
                    ty,
                } => (tree.text(other) == tree.text(name)).then_some(ty),
                _ => None,
            }),
            _ => {
                let created = self.file.only_creation(code);
                let around = created.and_then(|one| tree.around(one.pattern).next());
                around.and_then(|around| match *tree.kind(around) {
                    Kind::Let { ty, .. } | Kind::Param { ty, .. } => ty,
                    _ => None,
                })
            }
        };
        ty.is_some_and(|ty| PLAIN.contains(&tree.text(tree.node(ty).span)))
    }
}

fn make(to: Var, what: Shape, parts: Box<[(Part, Var)]>) -> StepKind {
    let base = None;
    StepKind::Make {
        to,
        what,
        parts,
        base,
    }
}
