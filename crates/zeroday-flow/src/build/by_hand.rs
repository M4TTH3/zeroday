//! Steps that the reader of Rust never makes, but one of another language can. They must not lose
//! any data.

use zeroday_ast::ExitKind;
use zeroday_ast::steps::{self, BodyBuilder, Callee, EndKind, Part, Shape, Spot, StepKind};

use super::*;

/// Writes the steps of a function. They need some code that they are about, which is Rust here.
struct ByHand<'a> {
    file: &'a File,
    function: NodeId,
    out: BodyBuilder,
}

impl ByHand<'_> {
    /// The first code with this text.
    fn code(&self, text: &str) -> NodeId {
        let tree = &self.file.tree;
        let mut all = tree.nodes();
        all.find(|&node| tree.text(tree.node(node).span) == text)
            .unwrap()
    }

    fn field(&self, name: &str) -> Part {
        let tree = &self.file.tree;
        let mut words = tree.tokens(tree.node(self.function).span).iter();
        Part::Field(*words.find(|&&word| tree.text(word) == name).unwrap())
    }

    /// The input with this name and number.
    fn input(&mut self, name: &str, number: u32) -> steps::Var {
        let pattern = self.code(name);
        let to = self.out.named(self.file.names.variable(pattern).unwrap());
        let param = self.file.tree.node(pattern).parent.unwrap();
        let (first, last) = (number, number);
        self.out.done_by(param, StepKind::Input { to, first, last });
        to
    }

    /// A value without a name, and the step that makes it.
    fn value(&mut self, code: &str, step: impl Fn(steps::Var) -> StepKind) -> steps::Var {
        let (node, to) = (self.code(code), self.out.var());
        self.out.done_by(node, step(to));
        self.out.has_value(node, to);
        to
    }

    fn call(&mut self, code: &str, args: &[steps::Var]) -> steps::Var {
        let callee = Callee::Function(self.file.tree.name_node(self.code(code)));
        self.value(code, |to| StepKind::Call {
            to,
            callee,
            args: args.into(),
        })
    }

    fn leave(&mut self, code: &str, how: ExitKind, value: Option<steps::Var>) {
        let how = Some(how);
        let end = EndKind::Leave { how, value };
        self.out.end(self.code(code), end);
    }
}

/// What the graph of these steps does after it got the inputs, one line for each step.
fn graph(code: &str, follows_errors: bool, write: impl Fn(&mut ByHand)) -> Vec<String> {
    let tree = zeroday_rust::read(code.to_owned());
    let is_function = |id: &NodeId| matches!(tree.kind(*id), Kind::Function { .. });
    let function = tree.nodes().find(is_function).unwrap();
    let files = vec![("src/lib.rs".to_owned(), tree)];
    let project = Project::new(files, Vec::new(), zeroday_libraries::known());
    let (file_id, file) = project.files().next().unwrap();
    let mut by_hand = ByHand {
        file,
        function,
        out: BodyBuilder::new(function),
    };
    write(&mut by_hand);
    let body = by_hand.out.finish();
    assert_eq!(body.mistakes(file), [""; 0]);

    let (fields, constants, errors) = (Fields::of(&project), HashSet::new(), HashSet::new());
    let about = Setting {
        project: &project,
        fields: &fields,
        shared_types: &SharedTypes::default(),
        errors: follows_errors.then_some(&errors),
        through_fields: false,
        given: &HashMap::new(),
        picked: &HashMap::new(),
        compared: &HashSet::new(),
        may_be_source: &|_| false,
    };
    let place = Place {
        file: file_id,
        node: function,
    };
    let mut builder = Builder::new(about, &constants, place, false);
    let code = Rc::new(Code::new(body));
    builder.codes.insert((function, false), Some(code));
    let (builder, result) = builder.run().unwrap();
    let graph = builder.finish(result);

    let names = fields.names_by_number();
    let path = |path: Path| {
        let text = fields.text(path, &names);
        // Without the number of other fields.
        let text = text.replace(|c: char| c == '/' || c.is_ascii_digit(), "");
        match text.is_empty() {
            true => text,
            false => format!(" [{text}]"),
        }
    };
    let text = |node: NodeId| file.tree.text(file.tree.node(node).span);
    let value = |value: &Value| match *value {
        Value::Fixed(_) => "nothing".to_owned(),
        Value::In(_, node, part) => format!("{}{}", text(node), path(part)),
    };
    let values = |values: &[Value]| values.iter().map(value).collect::<Vec<_>>().join(", ");
    let steps = graph.blocks.iter().flat_map(|block| &block.steps);
    let steps = steps.filter_map(|&id| {
        let Step { node, action } = graph.step(id);
        let to = |var: Var| if var == result { "result" } else { text(*node) };
        Some(match action {
            Action::Input(..) => return None,
            Action::Set(var, from) => format!("{} = {}", to(*var), values(from)),
            Action::Add(var, part, from) => {
                format!("{}{} += {}", to(*var), path(*part), value(from))
            }
            Action::Replace(_, _, part, from) => {
                format!("{}{} = {}", text(*node), path(*part), value(from))
            }
            Action::Call(call) => format!("{} gets {}", text(*node), values(&call.args)),
            other => format!("{other:?}"),
        })
    });
    steps.collect()
}

#[test]
fn a_field_gets_a_new_value_without_a_reference() {
    let code = "struct U { name: N } fn f(u: U, n: N) { u.name = n; run(u) }";
    let steps = graph(code, false, |by_hand| {
        let (u, n) = (by_hand.input("u", 0), by_hand.input("n", 1));
        let at = Spot::from(u).part(by_hand.field("name"));
        let node = by_hand.code("u.name = n");
        by_hand.out.done_by(node, StepKind::Replace { at, from: n });
        let ran = by_hand.call("run(u)", &[u]);
        by_hand.leave("run(u)", ExitKind::End, Some(ran));
    });
    assert_eq!(
        steps,
        ["u.name = n [.name] = n", "run(u) gets u", "result = run(u)"]
    );
}

#[test]
fn one_step_can_read_a_part_of_a_part() {
    let code = "struct U { a: A } struct A { b: B } fn f(u: U) { run(u.a.b) }";
    let steps = graph(code, false, |by_hand| {
        let u = by_hand.input("u", 0);
        let parts = [by_hand.field("a"), by_hand.field("b")];
        let from = Spot::from(u).part(parts[0]).part(parts[1]);
        let b = by_hand.value("u.a.b", |to| StepKind::Copy {
            to,
            from: from.clone(),
        });
        let ran = by_hand.call("run(u.a.b)", &[b]);
        by_hand.leave("run(u.a.b)", ExitKind::End, Some(ran));
    });
    assert_eq!(
        steps,
        ["run(u.a.b) gets u.a.b [.a.b]", "result = run(u.a.b)"]
    );
}

#[test]
fn a_throw_gives_back_an_error() {
    // For us, `throw e` makes a result and leaves with it.
    let throw = |follows_errors| {
        graph("fn f(e: E) { return e }", follows_errors, |by_hand| {
            let e = by_hand.input("e", 0);
            let result = by_hand.value("return e", |to| StepKind::Make {
                to,
                what: Shape::Result,
                parts: Box::new([(Part::Error, e)]),
                base: None,
            });
            by_hand.leave("return e", ExitKind::Error, Some(result));
        })
    };
    let steps = throw(true);
    assert_eq!(steps.last().unwrap(), "result [.(error)] += e");
    // An error is no data for a rule that does not follow them.
    let steps = throw(false);
    assert!(
        !steps.iter().any(|step| step.starts_with("result")),
        "{steps:?}"
    );
}
