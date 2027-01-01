//! Core steps that are put together by hand, without the code of a language.

use zeroday_ast::steps::{
    Body, BodyBuilder, BuiltIn, Callee, Const, EndKind, Is, Language, MacroRule, Mark, Part, Shape,
    Sign, Spot, StepKind, Test, Var,
};
use zeroday_ast::{
    ExitKind, FileId, Kind, LeavingMacros, NodeId, Order, Place, Project, Span, Tree, TreeBuilder,
    name_in_text,
};

/// A file in a language where each word is a step, and the function is all of it.
struct Words {
    project: Project,
    file: FileId,
    root: NodeId,
}

impl Words {
    fn new(text: &str) -> Self {
        let mut tree = TreeBuilder::default();
        let mut start = 0;
        let words: Vec<NodeId> = text
            .split(' ')
            .map(|word| {
                let span = Span {
                    start,
                    end: start + word.len() as u32,
                };
                start = span.end + 1;
                let segments = vec![span];
                let types = Vec::new();
                tree.add(Kind::Path { segments, types }, span)
            })
            .collect();
        let span = Span {
            start: 0,
            end: text.len() as u32,
        };
        let body = tree.add(
            Kind::Block {
                label: None,
                body: words,
                value: None,
            },
            span,
        );
        let root = tree.add(Kind::Async { body }, span);
        let other = Span { start: 0, end: 0 };
        let other = tree.add(Kind::File { items: Vec::new() }, other);
        let file = tree.add(
            Kind::File {
                items: vec![root, other],
            },
            span,
        );
        let tree = tree.finish(file, text.to_owned());
        let files = vec![("words".to_owned(), tree)];
        let project = Project::new(files, Vec::new(), zeroday_libraries::known());
        let file = project.files().next().unwrap().0;
        Words {
            project,
            file,
            root,
        }
    }

    fn tree(&self) -> &Tree {
        &self.project.file(self.file).tree
    }

    fn word(&self, word: &str) -> NodeId {
        let tree = self.tree();
        let mut all = tree.nodes();
        let is_it = |&id: &NodeId| tree.text(tree.node(id).span) == word;
        all.find(is_it).unwrap()
    }

    fn text(&self, body: &Body) -> String {
        body.text(self.project.file(self.file))
    }

    /// What runs after what, with only the code of each place.
    fn order(&self, body: &Body) -> String {
        let tree = self.tree();
        let text = Order::of_steps(tree, body).text(tree);
        tree.nodes().fold(text, |text, node| {
            let code = tree.text(tree.node(node).span);
            text.replace(&name_in_text(tree, node), &format!("`{code}`"))
        })
    }

    fn mistakes(&self, body: &Body) -> Vec<String> {
        body.mistakes(self.project.file(self.file))
    }
}

fn constant(body: &mut BodyBuilder, node: NodeId) -> Var {
    let to = body.var();
    let value = Const::Written;
    body.written(node, StepKind::Const { to, value });
    to
}

fn run(body: &mut BodyBuilder, node: NodeId, args: &[Var]) -> Var {
    let to = body.var();
    body.written(
        node,
        StepKind::Call {
            to,
            callee: Callee::Written,
            args: args.into(),
        },
    );
    to
}

fn end(body: &mut BodyBuilder, node: NodeId) {
    let how = Some(ExitKind::End);
    body.end(node, EndKind::Leave { how, value: None });
}

/// `if ask { yes } else { no }; after`. Only one side sets what the last call gets if `is_wrong`.
fn choice(words: &Words, is_wrong: bool) -> Body {
    let [ask, yes, no, after] = ["ask", "yes", "no", "after"].map(|word| words.word(word));
    let mut body = BodyBuilder::new(words.root);
    let on = run(&mut body, ask, &[]);
    let (is_true, is_false, last) = (body.block(), body.block(), body.block());
    let test = Some(Test { on, is: Is::True });
    let ways = vec![is_true, is_false];
    body.end(ask, EndKind::Branch { test, ways });
    let value = body.var();
    for (block, word, is) in [(is_true, yes, true), (is_false, no, false)] {
        body.start(block);
        let only_no_error = false;
        body.made(ask, StepKind::Mark(Mark::Answer { is, only_no_error }));
        let from = constant(&mut body, word).into();
        if is || !is_wrong {
            body.made(word, StepKind::Copy { to: value, from });
        }
        body.goto(word, last);
    }
    body.start(last);
    run(&mut body, after, &[value]);
    end(&mut body, after);
    body.finish()
}

#[test]
fn the_steps_of_a_choice_can_be_read() {
    let words = Words::new("ask yes no after");
    let body = choice(&words, false);
    assert_eq!(words.mistakes(&body), [""; 0]);
    let expected = "\
b0:  _0 = call ask()
     branch _0 is true: b1, else b2
b1:  mark ask is true
     _2 = const yes
     _1 = copy _2
     goto b3
b2:  mark ask is false
     _3 = const no
     _1 = copy _3
     goto b3
b3:  _4 = call after(_1)
     end value
";
    assert_eq!(words.text(&body), expected);
}

#[test]
fn every_step_can_be_read() {
    let words = Words::new("here there");
    let here = words.word("here");
    let sign = words.tree().node(here).span;
    let mut body = BodyBuilder::new(words.root);
    let [a, b, c] = [(); 3].map(|()| body.var());
    let (first, last) = (0, 1);
    let at = |part| Spot::from(a).part(part);
    let parts = [
        Part::Field(sign),
        Part::Number(1),
        Part::Last(0),
        Part::Case(here),
        Part::Ok,
        Part::Error,
        Part::At(b),
        Part::Any,
    ];
    let named = Shape::Type(here);
    let pair = || Box::new([(Part::Number(0), a), (Part::Number(1), b)]);
    let make = |what, base| StepKind::Make {
        to: c,
        what,
        parts: pair(),
        base,
    };
    let op = |sign| StepKind::Op {
        to: c,
        sign,
        args: Box::new([a, b]),
    };
    let call = |callee| StepKind::Call {
        to: c,
        callee,
        args: Box::new([a]),
    };
    let way = |is_mutable| StepKind::Ref {
        to: c,
        of: a.into(),
        is_mutable,
    };
    let value = Const::Bool(true);
    let mut steps = vec![
        StepKind::Input { to: a, first, last },
        StepKind::Const { to: b, value },
        way(false),
        way(true),
        op(Sign::Written(sign)),
        op(Sign::Equal),
        make(named, Some(c)),
        make(Shape::List, None),
        StepKind::Replace {
            at: at(Part::Ok),
            from: b,
        },
        StepKind::Add {
            at: at(Part::Ok),
            sign: Some(Sign::Written(sign)),
            from: b,
        },
        StepKind::Add {
            at: a.into(),
            sign: None,
            from: b,
        },
        call(Callee::Written),
        call(Callee::Value(b)),
        call(Callee::BuiltIn(BuiltIn::Next)),
        StepKind::Function {
            to: c,
            uses: Box::new([a, b]),
        },
        StepKind::Unknown {
            to: c,
            uses: Box::new([a, b]),
        },
        StepKind::Mark(Mark::Done),
        StepKind::Mark(Mark::Last(ExitKind::Error)),
    ];
    let copies = parts.map(|part| StepKind::Copy {
        to: c,
        from: at(part),
    });
    steps.splice(2..2, copies);
    steps.into_iter().for_each(|step| body.written(here, step));
    end(&mut body, here);
    let body = body.finish();
    assert_eq!(words.mistakes(&body), [""; 0]);
    let expected = "\
b0:  _0 = input 0 or 1
     _1 = const true
     _2 = copy _0.here
     _2 = copy _0.1
     _2 = copy _0.last-0
     _2 = copy _0.here
     _2 = copy _0.ok
     _2 = copy _0.error
     _2 = copy _0[_1]
     _2 = copy _0[?]
     _2 = ref _0
     _2 = ref mut _0
     _2 = op _0 here _1
     _2 = op _0 == _1
     _2 = make here {0: _0, 1: _1, .._2}
     _2 = make [_0, _1]
     replace _0.ok = _1
     add _0.ok here _1
     add _0 += _1
     _2 = call here(_0)
     _2 = call _1(_0)
     _2 = call next(_0)
     _2 = function [_0, _1]
     _2 = unknown [_0, _1]
     done here
     mark last error here
     end value
";
    assert_eq!(words.text(&body), expected);
}

#[test]
fn a_value_that_one_way_does_not_set_is_a_mistake() {
    let words = Words::new("ask yes no after");
    let body = choice(&words, true);
    assert_eq!(words.mistakes(&body), ["b3 reads _1, which has no value"]);
}

#[test]
fn a_step_about_other_code_is_a_mistake() {
    let words = Words::new("ask yes no after");
    let mut body = choice(&words, false);
    let tree = words.tree();
    let is_file = |&id: &NodeId| matches!(tree.kind(id), Kind::File { .. });
    body.blocks[1].steps[0].node = tree.nodes().find(is_file).unwrap();
    let expected = ["b1 has a step about line 1, which is somewhere else"];
    assert_eq!(words.mistakes(&body), expected);
}

#[test]
fn a_way_back_without_a_loop_is_a_mistake() {
    let words = Words::new("ask yes no after");
    let mut body = choice(&words, false);
    // From the second side to the first one, which the start of the function also leads to.
    let first = body.blocks[0].end.kind.ways()[0];
    body.blocks[2].end.kind = EndKind::Goto(first);
    assert_eq!(words.mistakes(&body), ["b2 goes back to b1"]);
    // And a branch with a test needs two ways.
    let EndKind::Branch { ways, .. } = &mut body.blocks[0].end.kind else {
        panic!("it has two ways");
    };
    ways.pop();
    assert!(words.mistakes(&body).contains(&"b0 has 1 ways".to_owned()));
}

#[test]
fn a_loop_goes_back_to_its_start() {
    let words = Words::new("before inside after");
    let [before, inside, after] = ["before", "inside", "after"].map(|word| words.word(word));
    let mut body = BodyBuilder::new(words.root);
    body.done(before);
    let (start, round, last) = (body.block(), body.block(), body.block());
    body.goto(before, start);
    body.start(start);
    body.any_of(inside, vec![round, last]);
    body.start(round);
    body.done(inside);
    body.goto(inside, start);
    body.start(last);
    body.done(after);
    end(&mut body, after);
    let body = body.finish();
    assert_eq!(words.mistakes(&body), [""; 0]);
    let expected = [
        "`before` -> `after` [ends End at `after`] | `inside`",
        "`after` [ends End at `after`] -> ",
        "`inside` -> `after` [ends End at `after`] | `inside`",
        "start `before inside after` -> `before`",
    ];
    assert_eq!(words.order(&body).lines().collect::<Vec<_>>(), expected);
}

/// What runs before what comes from the steps, and not from the code. So it also works for a
/// language that we made up.
#[test]
fn a_language_only_has_to_give_steps() {
    /// Runs the words from the last one to the first one.
    #[derive(Debug)]
    struct Backwards;

    impl Language for Backwards {
        fn body(&self, project: &Project, root: Place) -> Option<Body> {
            let tree = &project.file(root.file).tree;
            let Kind::Async { body } = *tree.kind(root.node) else {
                return None;
            };
            let Kind::Block { body: words, .. } = tree.kind(body) else {
                return None;
            };
            let mut steps = BodyBuilder::new(root.node);
            words.iter().rev().for_each(|&word| steps.done(word));
            end(&mut steps, body);
            Some(steps.finish())
        }

        fn rule(&self, _: &Project, _: &LeavingMacros, rule: &MacroRule) -> Body {
            BodyBuilder::new(rule.of.node).finish()
        }
    }

    let words = Words::new("one two three");
    let place = Place {
        file: words.file,
        node: words.root,
    };
    let body = Backwards.body(&words.project, place).unwrap();
    let expected = [
        "`one` [ends End at `one two three`] -> ",
        "`two` -> `one` [ends End at `one two three`]",
        "`three` -> `two`",
        "start `one two three` -> `three`",
    ];
    assert_eq!(words.order(&body).lines().collect::<Vec<_>>(), expected);
}
