//! Core steps that are put together by hand, without the code of a language.

mod support;

use support::words::Words;
use zeroday_ast::steps::{
    Body, BodyBuilder, BuiltIn, Callee, Const, EndKind, Is, Language, Mark, Part, Reader, Shape,
    Sign, Spot, StepKind, Test, Var,
};
use zeroday_ast::{ExitKind, Kind, NodeId, Place, Project};

fn constant(body: &mut BodyBuilder, node: NodeId) -> Var {
    let to = body.var();
    let value = Const::Name(node);
    body.done_by(node, StepKind::Const { to, value });
    to
}

fn run(body: &mut BodyBuilder, node: NodeId, args: &[Var]) -> Var {
    let to = body.var();
    body.done_by(
        node,
        StepKind::Call {
            to,
            callee: Callee::Function(node),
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
     _2 = name yes
     _1 = copy _2
     goto b3
b2:  mark ask is false
     _3 = name no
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
        Part::Inside,
        Part::Case(here),
        Part::Ok,
        Part::Some,
        Part::Error,
        Part::At(b),
        Part::Any,
        Part::Behind,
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
        call(Callee::Function(here)),
        call(Callee::Method(sign)),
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
    for step in steps {
        match step {
            StepKind::Mark(Mark::Done) => body.done(here),
            _ => body.made(here, step),
        }
    }
    end(&mut body, here);
    let body = body.finish();
    assert_eq!(words.mistakes(&body), [""; 0]);
    let expected = "\
b0:  _0 = input 0 or 1
     _1 = const true
     _2 = copy _0.here
     _2 = copy _0.1
     _2 = copy _0.last-0
     _2 = copy _0.inside
     _2 = copy _0.here
     _2 = copy _0.ok
     _2 = copy _0.some
     _2 = copy _0.error
     _2 = copy _0[_1]
     _2 = copy _0[?]
     _2 = copy _0.*
     _2 = ref _0
     _2 = ref mut _0
     _2 = op _0 here _1
     _2 = op _0 == _1
     _2 = make here {0: _0, 1: _1, .._2}
     _2 = make [_0, _1]
     replace _0.ok = _1
     add _0.ok here _1
     add _0 <- _1
     _2 = call here(_0)
     _2 = call .here(_0)
     _2 = call value _1(_0)
     _2 = call next(_0)
     _2 = function [_0, _1]
     _2 = unknown [_0, _1]
     done here
     mark last error here
     end value
";
    assert_eq!(words.text(&body), expected);
}

/// A `.0` is a number, and not the name of a field.
#[test]
fn a_name_and_a_number_look_different() {
    let words = Words::new("pair 0");
    let pair = words.word("pair");
    let mut body = BodyBuilder::new(words.root);
    let on = constant(&mut body, pair);
    let tree = words.tree();
    let name = tree.node(words.word("0")).span;
    for part in [Part::Number(0), Part::Field(name)] {
        let (to, from) = (body.var(), Spot::from(on).part(part));
        body.done_by(pair, StepKind::Copy { to, from });
    }
    end(&mut body, pair);
    let expected = "\
b0:  _0 = name pair
     _1 = copy _0.0
     _2 = copy _0.\"0\"
     end value
";
    assert_eq!(words.text(&body.finish()), expected);
}

#[test]
fn a_value_that_one_way_does_not_set_is_a_mistake() {
    let words = Words::new("ask yes no after");
    let body = choice(&words, true);
    assert_eq!(words.mistakes(&body), ["b3 reads _1, which has no value"]);
}

/// Each of these reads a variable in another way.
#[test]
fn a_value_from_nowhere_is_always_a_mistake() {
    let words = Words::new("one two");
    let [one, two] = ["one", "two"].map(|word| words.word(word));
    let reads: [&dyn Fn(Var, Var) -> StepKind; 5] = [
        &|to, from| StepKind::Copy {
            to,
            from: Spot::from(to).part(Part::At(from)),
        },
        &|to, from| StepKind::Make {
            to,
            what: Shape::Tuple,
            parts: Box::default(),
            base: Some(from),
        },
        &|to, from| StepKind::Replace {
            at: to.into(),
            from,
        },
        &|to, from| StepKind::Call {
            to,
            callee: Callee::Value(from),
            args: Box::default(),
        },
        &|to, from| StepKind::Unknown {
            to,
            uses: Box::new([from]),
        },
    ];
    for read in reads {
        let mut body = BodyBuilder::new(words.root);
        let known = constant(&mut body, two);
        let unknown = body.var();
        body.done_by(one, read(known, unknown));
        end(&mut body, one);
        let expected = ["b0 reads _1, which has no value"];
        assert_eq!(words.mistakes(&body.finish()), expected);
    }
}

#[test]
fn a_step_about_other_code_is_a_mistake() {
    let words = Words::new("ask yes no after");
    let mut body = choice(&words, false);
    let tree = words.tree();
    let is_file = |&id: &NodeId| matches!(tree.kind(id), Kind::File { .. });
    let file = tree.nodes().find(is_file).unwrap();
    let elsewhere = "b3 has a step about line 1, which is somewhere else";
    let after = std::mem::replace(&mut body.blocks[3].steps[0].node, file);
    let no_call = "the call in line 1 does not look like one";
    assert_eq!(words.mistakes(&body), [elsewhere, no_call]);
    // The end of a block counts too.
    body.blocks[3].steps[0].node = after;
    body.blocks[3].end.node = file;
    assert_eq!(words.mistakes(&body), [elsewhere]);
}

#[test]
fn a_wrong_answer_is_a_mistake() {
    let words = Words::new("ask yes no after");
    let mut body = choice(&words, false);
    let EndKind::Branch { ways, .. } = &mut body.blocks[0].end.kind else {
        panic!("it has two ways");
    };
    ways.swap(0, 1);
    let expected = ["b0 has the two answers the wrong way round"];
    assert_eq!(words.mistakes(&body), expected);
    let mut body = choice(&words, false);
    body.blocks[2].steps.remove(0);
    let expected = ["the question in line 1 can only be true"];
    assert_eq!(words.mistakes(&body), expected);
}

/// Without the check, its first steps are lost, because only the second start has a place.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a block starts once")]
fn a_block_cannot_start_twice() {
    let words = Words::new("one");
    let mut body = BodyBuilder::new(words.root);
    let block = body.block();
    body.goto(words.root, block);
    body.start(block);
    body.start(block);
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

/// Without this, a test for the code after an `if` would say that nobody gets there.
#[test]
fn an_end_that_somebody_forgot_is_a_mistake() {
    let words = Words::new("ask yes no after");
    let [ask, yes] = ["ask", "yes"].map(|word| words.word(word));
    for is_started in [false, true] {
        let mut body = BodyBuilder::new(words.root);
        let on = run(&mut body, ask, &[]);
        let (is_true, is_false) = (body.block(), body.block());
        let test = Some(Test { on, is: Is::True });
        let ways = vec![is_true, is_false];
        body.end(ask, EndKind::Branch { test, ways });
        body.start(is_true);
        end(&mut body, yes);
        if is_started {
            body.start(is_false);
        }
        let expected = ["nobody said what comes after line 1"];
        assert_eq!(words.mistakes(&body.finish()), expected, "{is_started}");
    }
}

#[test]
fn what_nobody_sets_or_says_is_a_mistake() {
    let words = Words::new("one two");
    let [one, two] = ["one", "two"].map(|word| words.word(word));
    let mistakes = |add: &dyn Fn(&mut BodyBuilder)| {
        let mut body = BodyBuilder::new(words.root);
        add(&mut body);
        words.mistakes(&body.finish())
    };
    let value = mistakes(&|body| {
        let var = body.var();
        body.has_value(two, var);
        end(body, one);
    });
    assert_eq!(value, ["_0 is the value of some code, but nobody sets it"]);
    let lost = mistakes(&|body| {
        let var = constant(body, one);
        body.has_value(one, var);
        end(body, one);
    });
    assert_eq!(lost, ["the value of line 1 is lost"]);
    let open = mistakes(&|body| {
        let (to, value) = (body.var(), Const::Nothing);
        body.made(two, StepKind::Const { to, value });
        end(body, one);
    });
    assert_eq!(open, ["nobody said that the code in line 1 is done"]);
    let twice = mistakes(&|body| {
        body.done(two);
        body.done(two);
        end(body, one);
    });
    assert_eq!(twice, ["the code in line 1 is done twice"]);
    let inputs = mistakes(&|body| {
        for (first, last) in [(0, 0), (0, 1), (1, 1), (3, 2)] {
            let to = body.var();
            body.made(one, StepKind::Input { to, first, last });
        }
        body.done(one);
        end(body, one);
    });
    assert_eq!(
        inputs,
        ["there is another input 1", "there is another input 2"]
    );
    let silent = EndKind::Leave {
        how: None,
        value: None,
    };
    let last = mistakes(&|body| body.end(one, silent.clone()));
    assert_eq!(last, ["nobody said how the function ends in line 1"]);
    let said = mistakes(&|body| {
        let after = body.block();
        body.done_by(one, StepKind::Mark(Mark::Last(ExitKind::End)));
        body.goto(one, after);
        body.start(after);
        body.end(one, silent.clone());
    });
    assert_eq!(said, [""; 0]);
}

/// In Java, the code of a `finally` is there once for each way out.
#[test]
fn code_can_have_several_values() {
    let words = Words::new("ask close");
    let [ask, close] = ["ask", "close"].map(|word| words.word(word));
    let mut body = BodyBuilder::new(words.root);
    let both = [body.block(), body.block()];
    body.any_of(ask, both.to_vec());
    let values = both.map(|block| {
        body.start(block);
        let value = run(&mut body, close, &[]);
        body.has_value(close, value);
        end(&mut body, ask);
        value
    });
    assert_eq!(body.value_of(close), Some(values[1]));
    let body = body.finish();
    assert_eq!(words.mistakes(&body), [""; 0]);
    assert!(body.values_of(close).eq(values));
    assert_eq!(body.values_of(ask).count(), 0);
}

#[test]
fn a_value_knows_the_step_that_made_it() {
    let words = Words::new("ask yes no after");
    let body = choice(&words, false);
    let var = |block: usize, step: usize| body.blocks[block].steps[step].kind.sets();
    let made = |var: Option<Var>| body.made_by(var.unwrap()).map(|step| step.node);
    assert_eq!(made(var(0, 0)), Some(words.word("ask")));
    assert_eq!(made(var(2, 1)), Some(words.word("no")));
    // This one is set on both sides.
    assert_eq!(made(var(2, 2)), None);
}

/// Two empty sides of an `if` do the same.
#[test]
fn several_ways_to_one_block_are_one() {
    let words = Words::new("ask after");
    let [ask, after] = ["ask", "after"].map(|word| words.word(word));
    let mut body = BodyBuilder::new(words.root);
    let (one, other, last) = (body.block(), body.block(), body.block());
    body.any_of(ask, vec![one, other, last]);
    for side in [one, other] {
        body.start(side);
        body.goto(ask, last);
    }
    body.start(last);
    body.done(after);
    end(&mut body, after);
    let body = body.finish();
    assert_eq!(words.mistakes(&body), [""; 0]);
    let expected = "\
b0:  goto b1
b1:  done after
     end value
";
    assert_eq!(words.text(&body), expected);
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
        fn body(&self, project: &Project, root: Place, _: Reader) -> Option<Body> {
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
    }

    let words = Words::new("one two three");
    let place = Place {
        file: words.file,
        node: words.root,
    };
    let body = Backwards.body(&words.project, place, Reader::Data).unwrap();
    let expected = [
        "`one` [ends End at `one two three`] -> ",
        "`two` -> `one` [ends End at `one two three`]",
        "`three` -> `two`",
        "start `one two three` -> `three`",
    ];
    assert_eq!(words.order(&body).lines().collect::<Vec<_>>(), expected);
}
