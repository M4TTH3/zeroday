//! Random functions, each one built twice: with the real builder, and as a model that leaves
//! nothing out. What runs after what has to be the same.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use support::words::Words;
use zeroday_ast::steps::{BlockId, Body, BodyBuilder, Const, EndKind, Is, Mark, StepKind, Test};
use zeroday_ast::{ExitKind, Kind, NodeId};

/// Numbers that look random, but are the same in each run.
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % count
    }
}

/// A block of the model.
#[derive(Default)]
struct Simple {
    words: Vec<NodeId>,
    ways: Vec<usize>,
    /// Whether the function ends after it.
    is_end: bool,
}

/// Code that still has to be closed.
enum Open {
    Choice { others: Vec<usize>, after: usize },
    Loop { again: usize, after: usize },
}

struct Pair<'a> {
    random: Random,
    words: std::slice::Iter<'a, NodeId>,
    root: NodeId,
    real: BodyBuilder,
    /// The real block for each one of the model.
    blocks: Vec<BlockId>,
    model: Vec<Simple>,
    current: usize,
    open: Vec<Open>,
}

impl Pair<'_> {
    fn block(&mut self) -> usize {
        self.blocks.push(self.real.block());
        self.model.push(Simple::default());
        self.model.len() - 1
    }

    fn start(&mut self, block: usize) {
        self.real.start(self.blocks[block]);
        self.current = block;
    }

    fn go(&mut self, ways: &[usize]) {
        let all: Vec<BlockId> = ways.iter().map(|&way| self.blocks[way]).collect();
        match all[..] {
            [only] => self.real.goto(self.root, only),
            [_, _] if self.random.below(2) == 0 => {
                let (on, value) = (self.real.var(), Const::Bool(true));
                let kind = StepKind::Const { to: on, value };
                self.real.done_by(self.root, kind);
                let test = Some(Test { on, is: Is::True });
                let kind = EndKind::Branch { test, ways: all };
                self.real.end(self.root, kind);
            }
            _ => self.real.any_of(self.root, all),
        }
        self.model[self.current].ways = ways.to_vec();
    }

    fn leave(&mut self) {
        let how = Some(ExitKind::Return);
        let kind = EndKind::Leave { how, value: None };
        self.real.end(self.root, kind);
        self.model[self.current].is_end = true;
    }

    /// Nobody gets to what comes next.
    fn start_dead_code(&mut self) {
        let dead = self.block();
        self.start(dead);
    }

    fn open_choice(&mut self) {
        let after = self.block();
        let mut others: Vec<usize> = (0..=self.random.below(3)).map(|_| self.block()).collect();
        let mut ways = others.clone();
        // Like an `if` without an `else`.
        ways.extend((self.random.below(3) == 0).then_some(after));
        self.go(&ways);
        self.start(others.remove(0));
        self.open.push(Open::Choice { others, after });
    }

    fn open_loop(&mut self) {
        let (again, after) = (self.block(), self.block());
        self.go(&[again]);
        self.start(again);
        if self.random.below(2) == 0 {
            let inside = self.block();
            self.go(&[inside, after]);
            self.start(inside);
        }
        self.open.push(Open::Loop { again, after });
    }

    /// Ends the last code that is open, or only one side of a choice.
    fn close(&mut self) {
        match self.open.pop() {
            Some(Open::Choice { mut others, after }) => {
                self.go(&[after]);
                match others.pop() {
                    Some(next) => {
                        self.start(next);
                        self.open.push(Open::Choice { others, after });
                    }
                    None => self.start(after),
                }
            }
            Some(Open::Loop { again, after }) => {
                self.go(&[again]);
                self.start(after);
            }
            None => {}
        }
    }

    /// `break` or `continue`, also of a loop further out.
    fn jump(&mut self) {
        let ways = self.open.iter().filter_map(|open| match *open {
            Open::Loop { again, after } => Some([again, after]),
            Open::Choice { .. } => None,
        });
        let ways: Vec<usize> = ways.flatten().collect();
        if !ways.is_empty() {
            let way = ways[self.random.below(ways.len())];
            self.go(&[way]);
            self.start_dead_code();
        }
    }

    fn add_something(&mut self) {
        match self.random.below(12) {
            0..=3 => {
                if let Some(&word) = self.words.next() {
                    self.real.done(word);
                    self.model[self.current].words.push(word);
                }
            }
            4 | 5 => self.open_choice(),
            6 => self.open_loop(),
            7 | 8 => self.close(),
            9 => self.jump(),
            10 => {
                self.leave();
                self.start_dead_code();
            }
            _ => {
                // `loop {}`
                let again = self.block();
                self.go(&[again]);
                self.start(again);
                self.go(&[again]);
                self.start_dead_code();
            }
        }
    }
}

/// The blocks of a body in the form of the model.
fn simple(body: &Body) -> Vec<Simple> {
    let blocks = body.blocks.iter().map(|block| {
        let steps = block.steps.iter();
        let words = steps.filter(|step| step.kind == StepKind::Mark(Mark::Done));
        Simple {
            words: words.map(|step| step.node).collect(),
            ways: block.end.kind.ways().iter().map(|to| to.index()).collect(),
            is_end: matches!(block.end.kind, EndKind::Leave { .. }),
        }
    });
    blocks.collect()
}

/// The blocks that somebody gets to from some others.
fn reached_from(blocks: &[Simple], mut todo: Vec<usize>, skips: bool) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    while let Some(block) = todo.pop() {
        let goes_on = !skips || blocks[block].words.is_empty();
        if seen.insert(block) && goes_on {
            todo.extend(&blocks[block].ways);
        }
    }
    seen
}

/// For the start and for each word, which words can come next. `None` is the start, and the end.
fn what_comes_next(blocks: &[Simple]) -> BTreeMap<Option<NodeId>, BTreeSet<Option<NodeId>>> {
    let first = |ways: Vec<usize>| {
        let reached = reached_from(blocks, ways, true).into_iter();
        let next = reached.filter_map(|block| match blocks[block].words.first() {
            Some(&word) => Some(Some(word)),
            None => blocks[block].is_end.then_some(None),
        });
        next.collect::<BTreeSet<_>>()
    };
    let mut all = BTreeMap::from([(None, first(vec![0]))]);
    for block in blocks {
        for pair in block.words.windows(2) {
            all.insert(Some(pair[0]), BTreeSet::from([Some(pair[1])]));
        }
        if let Some(&last) = block.words.last() {
            let mut next = first(block.ways.clone());
            next.extend(block.is_end.then_some(None));
            all.insert(Some(last), next);
        }
    }
    all
}

#[test]
fn the_builder_only_leaves_out_what_changes_nothing() {
    let words = Words::new(&["word"; 40].join(" "));
    let tree = words.tree();
    let is_word = |&node: &NodeId| matches!(tree.kind(node), Kind::Path { .. });
    let all: Vec<NodeId> = tree.nodes().filter(is_word).collect();
    for seed in 1..=2_000 {
        let real = BodyBuilder::new(words.root);
        let mut pair = Pair {
            random: Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed)),
            words: all.iter(),
            root: words.root,
            blocks: vec![real.current()],
            real,
            model: vec![Simple::default()],
            current: 0,
            open: Vec::new(),
        };
        (0..40).for_each(|_| pair.add_something());
        while !pair.open.is_empty() {
            pair.close();
        }
        pair.leave();
        let body = pair.real.finish();
        let text = words.text(&body);
        assert_eq!(words.mistakes(&body), [""; 0], "{seed}\n{text}");
        let blocks = simple(&body);
        assert_eq!(
            what_comes_next(&blocks),
            what_comes_next(&pair.model),
            "{seed}\n{text}"
        );
        // One pass through the blocks is enough to know this.
        let reached = reached_from(&blocks, vec![0], false);
        let found = (0..).zip(body.reached()).filter(|&(_, is)| is);
        assert!(found.map(|(block, _)| block).eq(reached), "{seed}\n{text}");
    }
}
