//! A route through code that is no Rust at all. The language here is made up, and only this test
//! knows it. So the engine needs nothing but a tree with names, and core steps.

use std::collections::HashSet;
use std::iter::Peekable;
use std::sync::Arc;

use zeroday_ast::steps::{
    Body, BodyBuilder, Callee, Const, EndKind, Is, Language, Reader, Spot, StepKind, Test, Var,
};
use zeroday_ast::{ExitKind, Kind, Libraries, NodeId, Place, Project, Span, Tree, TreeBuilder};
use zeroday_flow::{Options, Taint, call, find_routes};

/// A function is a line such as `save(text)`, and the lines of its code start with two spaces. Each
/// one is a call. `name = f(x)` gives the result a name, `stop unless f(x)` leaves the function,
/// and `again if f(x)` starts with the first line again. A text has quotes and no spaces.
#[derive(Debug)]
struct Small;

/// Reads code of the small language into a tree.
struct SmallReader {
    tree: TreeBuilder,
    text: String,
    /// The names that the function has so far.
    names: HashSet<String>,
}

impl SmallReader {
    fn read(text: &str) -> Tree {
        let mut reader = SmallReader {
            tree: TreeBuilder::new(&Small),
            text: text.to_owned(),
            names: HashSet::new(),
        };
        let mut start = 0;
        let lines: Vec<Span> = text
            .split_inclusive('\n')
            .map(|line| {
                let begin = start;
                start += line.len() as u32;
                let end = begin + line.trim_end().len() as u32;
                Span { start: begin, end }
            })
            .filter(|line| line.start < line.end)
            .collect();
        let mut lines = lines.into_iter().peekable();
        let mut items = Vec::new();
        while let Some(head) = lines.next() {
            items.push(reader.function(head, &mut lines));
        }
        let all = Span {
            start: 0,
            end: start,
        };
        let file = reader.tree.add(Kind::File { items }, all);
        reader.tree.finish(file, reader.text)
    }

    fn of(&self, span: Span) -> &str {
        &self.text[span.start as usize..span.end as usize]
    }

    /// The words of a line, and where they are.
    fn words(&mut self, line: Span) -> Vec<Span> {
        let mut words = Vec::new();
        let mut start = line.start;
        let text = self.of(line).to_owned();
        for word in text.split([' ', '(', ')', ',']) {
            let end = start + word.len() as u32;
            if !word.is_empty() {
                words.push(Span { start, end });
                self.tree.token(Span { start, end });
            }
            start = end + 1;
        }
        words
    }

    fn function(&mut self, head: Span, lines: &mut Peekable<impl Iterator<Item = Span>>) -> NodeId {
        let words = self.words(head);
        self.names.clear();
        let params = words[1..].iter().map(|&name| self.input(name)).collect();
        let mut body = Vec::new();
        let mut end = head.end;
        while let Some(line) = lines.next_if(|&line| self.of(line).starts_with(' ')) {
            body.push(self.line(line));
            end = line.end;
        }
        let inside = Span {
            start: head.end,
            end,
        };
        let block = Kind::Block {
            label: None,
            body,
            value: None,
        };
        let function = Kind::Function {
            name: words[0],
            params,
            result: None,
            body: Some(self.tree.add(block, inside)),
        };
        let all = Span {
            start: head.start,
            end,
        };
        self.tree.add(function, all)
    }

    fn input(&mut self, name: Span) -> NodeId {
        let param = Kind::Param {
            pattern: self.variable(name),
            ty: None,
            mutable: false,
        };
        self.tree.add(param, name)
    }

    fn variable(&mut self, name: Span) -> NodeId {
        self.names.insert(self.of(name).to_owned());
        let binding = Kind::Binding {
            name,
            mutable: true,
            inner: None,
        };
        self.tree.add(binding, name)
    }

    fn line(&mut self, line: Span) -> NodeId {
        let words = self.words(line);
        let second = words.get(1).map_or("", |&word| self.of(word));
        let all = Span {
            start: words[0].start,
            end: line.end,
        };
        match second {
            "=" => {
                let value = self.call(&words[2..], line.end);
                let assign = match self.names.contains(self.of(words[0])) {
                    true => Kind::Assign {
                        target: self.name(words[0]),
                        op: None,
                        value,
                    },
                    false => Kind::Let {
                        pattern: self.variable(words[0]),
                        ty: None,
                        value: Some(value),
                        otherwise: None,
                    },
                };
                self.tree.add(assign, all)
            }
            "if" | "unless" => {
                let name = match second {
                    "if" => "again",
                    _ => "stop",
                };
                let children = vec![self.call(&words[2..], line.end)];
                self.tree.add(Kind::Other { name, children }, all)
            }
            _ => self.call(&words, line.end),
        }
    }

    fn call(&mut self, words: &[Span], end: u32) -> NodeId {
        let callee = self.name(words[0]);
        let args = words[1..].iter().map(|&arg| self.name(arg)).collect();
        let start = words[0].start;
        self.tree
            .add(Kind::Call { callee, args }, Span { start, end })
    }

    /// `name`, `web::ask` or `"text"`.
    fn name(&mut self, span: Span) -> NodeId {
        let mut segments = Vec::new();
        let mut start = span.start;
        for word in self.of(span).split("::") {
            let end = start + word.len() as u32;
            segments.push(Span { start, end });
            start = end + 2;
        }
        let kind = match self.of(span).starts_with('"') {
            true => Kind::Literal(zeroday_ast::Literal::Text),
            false => Kind::Path {
                segments,
                types: Vec::new(),
            },
        };
        self.tree.add(kind, span)
    }
}

impl Language for Small {
    fn body(&self, project: &Project, root: Place, _: Reader) -> Option<Body> {
        let file = project.file(root.file);
        let tree = &file.tree;
        let mut out = BodyBuilder::new(root.node);
        let named = |out: &mut BodyBuilder, code: NodeId| -> Option<Var> {
            Some(out.named(file.names.variable(code)?))
        };
        for (number, &input) in (0..).zip(tree.inputs(root.node)) {
            let to = named(&mut out, tree.input(input)?.pattern)?;
            let (first, last) = (number, number);
            out.done_by(input, StepKind::Input { to, first, last });
        }
        let body = tree.body(root.node)?;
        let Kind::Block { body: lines, .. } = tree.kind(body) else {
            return None;
        };
        let (first, end) = (out.block(), out.block());
        out.goto(root.node, first);
        out.start(first);
        for &line in lines {
            let code = match tree.kind(line) {
                Kind::Let { value, .. } => (*value)?,
                Kind::Assign { value, .. } => *value,
                Kind::Other { children, .. } => children[0],
                _ => line,
            };
            let call = tree.call(code)?;
            let args = call.args.iter().map(|&arg| {
                let to = match named(&mut out, arg) {
                    Some(from) => {
                        let (to, from) = (out.var(), Spot::from(from));
                        out.done_by(arg, StepKind::Copy { to, from });
                        to
                    }
                    None => {
                        let (to, value) = (out.var(), Const::Text);
                        out.done_by(arg, StepKind::Const { to, value });
                        to
                    }
                };
                out.has_value(arg, to);
                to
            });
            let args = args.collect();
            let result = out.var();
            let callee = Callee::Function(tree.name_node(code));
            let to = result;
            out.done_by(code, StepKind::Call { to, callee, args });
            out.has_value(code, result);
            match tree.kind(line) {
                Kind::Let { pattern: name, .. } | Kind::Assign { target: name, .. } => {
                    let (to, from) = (named(&mut out, *name)?, Spot::from(result));
                    out.done_by(line, StepKind::Copy { to, from });
                }
                Kind::Other { name, .. } => {
                    let after = out.block();
                    let ways = match *name {
                        "stop" => vec![after, end],
                        _ => vec![first, after],
                    };
                    let (on, is) = (result, Is::True);
                    let test = Some(Test { on, is });
                    out.end(line, EndKind::Branch { test, ways });
                    out.start(after);
                }
                _ => {}
            }
        }
        out.goto(body, end);
        out.start(end);
        let how = Some(ExitKind::End);
        out.end(body, EndKind::Leave { how, value: None });
        Some(out.finish())
    }
}

/// Each route from `web::ask` into the text of an SQL command, as the lines it goes through.
fn routes(code: &str) -> Vec<Vec<usize>> {
    let files = vec![("main.small".to_owned(), SmallReader::read(code))];
    // Nothing about Rust or one of its libraries.
    let libraries = Arc::new(Libraries::new([]));
    let project = Project::new(files, Vec::new(), libraries);
    for (file, one) in project.files() {
        for node in one.tree.nodes() {
            if let Kind::Function { .. } = one.tree.kind(node) {
                let body = Small.body(&project, Place { file, node }, Reader::Data);
                assert_eq!(body.unwrap().mistakes(one), [""; 0], "{code}");
            }
        }
    }
    let rule = Taint::new()
        .source(call("web::ask"))
        .sink(call("database::run").arg(0))
        .trusted_check(call("text::is_plain").arg(0));
    let outcome = find_routes(&project, &rule, Options::default());
    let line = |place: Place| {
        let tree = &project.file(place.file).tree;
        tree.line(tree.node(place.node).span.start)
    };
    let routes = outcome.routes.iter();
    let lines =
        |route: &zeroday_flow::Route| route.stops.iter().map(|stop| line(stop.place)).collect();
    routes.map(lines).collect()
}

#[test]
fn data_goes_through_calls_and_names() {
    let code = "\
search()
  name = web::ask()
  sql = text::join(\"select\" name)
  database::run(sql)
";
    assert_eq!(routes(code), [[2, 3, 4]]);
    let other = code.replace("run(sql)", "run(\"select\" name)");
    assert_eq!(routes(&other), [[0; 0]; 0]);
}

#[test]
fn data_goes_through_other_functions() {
    let code = "\
save(text)
  other = text::trim(text)
  database::run(other)
search()
  name = web::ask()
  save(name)
";
    assert_eq!(routes(code), [[5, 6, 1, 2, 3]]);
}

#[test]
fn another_value_and_a_check_end_the_route() {
    let overwritten = "\
search()
  name = web::ask()
  name = text::get(\"fixed\")
  database::run(name)
";
    assert_eq!(routes(overwritten), [[0; 0]; 0]);
    let checked = "\
search()
  name = web::ask()
  stop unless text::is_plain(name)
  database::run(name)
";
    assert_eq!(routes(checked), [[0; 0]; 0]);
    let other_check = checked.replace("is_plain", "is_long");
    assert_eq!(routes(&other_check), [[2, 4]]);
}

#[test]
fn data_comes_around_in_a_loop() {
    let code = "\
search(name)
  database::run(name)
  name = web::ask()
  again if web::has_more()
";
    assert_eq!(routes(code), [[3, 2]]);
}
