//! Puts a [`Body`] together, one step after another.

use std::collections::{HashMap, HashSet};

use super::{Block, BlockId, Body, End, EndKind, Mark, Step, StepKind, Var};
use crate::{NodeId, VariableId};

/// A [`Body`] that is not done yet.
///
/// There is always one current block, which gets each new step. Start a block only when all code
/// that leads to it is there, and only the end of a loop can come later. This way the blocks are in
/// the order that [`Body::blocks`] promises.
#[derive(Debug)]
pub struct BodyBuilder {
    root: NodeId,
    blocks: Vec<Open>,
    /// The blocks in the order they started.
    started: Vec<BlockId>,
    current: BlockId,
    names: Vec<Option<VariableId>>,
    known: HashMap<VariableId, Var>,
    values: Vec<(NodeId, Var)>,
    /// The last value of each piece of code.
    last_values: HashMap<NodeId, Var>,
}

/// A block that can still get more steps.
#[derive(Debug, Default)]
struct Open {
    steps: Vec<Step>,
    end: Option<End>,
    has_started: bool,
    /// Whether some way from the start leads here.
    is_reached: bool,
}

impl BodyBuilder {
    /// An empty one. The first block has started.
    pub fn new(root: NodeId) -> Self {
        let first = Open {
            has_started: true,
            is_reached: true,
            ..Open::default()
        };
        BodyBuilder {
            root,
            blocks: vec![first],
            started: vec![BlockId(0)],
            current: BlockId(0),
            names: Vec::new(),
            known: HashMap::new(),
            values: Vec::new(),
            last_values: HashMap::new(),
        }
    }

    // Variables

    /// A variable without a name.
    pub fn var(&mut self) -> Var {
        self.names.push(None);
        Var(self.names.len() as u32 - 1)
    }

    /// The one for a variable of the code. It is always the same one.
    pub fn named(&mut self, name: VariableId) -> Var {
        if let Some(&var) = self.known.get(&name) {
            return var;
        }
        let var = self.var();
        self.names[var.index()] = Some(name);
        self.known.insert(name, var);
        var
    }

    /// Whether somebody asked for this variable before.
    pub fn is_known(&self, name: VariableId) -> bool {
        self.known.contains_key(&name)
    }

    /// Notes which variable has the value of some code. If it has several, call this for each.
    pub fn has_value(&mut self, code: NodeId, var: Var) {
        self.values.push((code, var));
        self.last_values.insert(code, var);
    }

    /// The variable that has the value of some code. If there are several, the last one.
    pub fn value_of(&self, code: NodeId) -> Option<Var> {
        self.last_values.get(&code).copied()
    }

    // Blocks

    /// A block that starts later. Something has to lead to it first.
    pub fn block(&mut self) -> BlockId {
        self.blocks.push(Open::default());
        BlockId(self.blocks.len() as u32 - 1)
    }

    /// The block that gets the next step.
    pub fn current(&self) -> BlockId {
        self.current
    }

    /// Starts a block. To go on in one that has started before, use [`BodyBuilder::resume`].
    pub fn start(&mut self, block: BlockId) {
        let open = &mut self.blocks[block.index()];
        debug_assert!(!open.has_started, "a block starts once");
        open.has_started = true;
        self.started.push(block);
        self.current = block;
    }

    /// Goes back to a block that started before and has no end yet.
    pub fn resume(&mut self, block: BlockId) {
        self.current = block;
    }

    /// Whether the current block can run. Code after a `return` cannot.
    pub fn is_reached(&self) -> bool {
        self.blocks[self.current.index()].is_reached
    }

    // Steps

    /// Adds the last step of some code. After it, all of that code has run.
    pub fn done_by(&mut self, node: NodeId, kind: StepKind) {
        self.step(node, true, kind);
    }

    /// Adds a step that some code needs in between, before all of it has run.
    pub fn made(&mut self, node: NodeId, kind: StepKind) {
        self.step(node, false, kind);
    }

    /// Says that some code is done.
    pub fn done(&mut self, node: NodeId) {
        self.done_by(node, StepKind::Mark(Mark::Done));
    }

    fn step(&mut self, node: NodeId, is_done: bool, kind: StepKind) {
        let block = &mut self.blocks[self.current.index()];
        debug_assert!(block.end.is_none(), "nothing comes after the end");
        block.steps.push(Step {
            node,
            is_done,
            kind,
        });
    }

    /// Ends the current block. Another one has to start before the next step.
    pub fn end(&mut self, node: NodeId, kind: EndKind) {
        self.end_block(self.current, node, kind);
    }

    /// Ends one of the blocks.
    pub fn end_block(&mut self, block: BlockId, node: NodeId, kind: EndKind) {
        let is_reached = self.blocks[block.index()].is_reached;
        for to in kind.ways() {
            self.blocks[to.index()].is_reached |= is_reached;
        }
        let end = &mut self.blocks[block.index()].end;
        debug_assert!(end.is_none(), "a block ends once");
        *end = Some(End { node, kind });
    }

    /// Goes on in another block.
    pub fn goto(&mut self, node: NodeId, to: BlockId) {
        self.end(node, EndKind::Goto(to));
    }

    /// Goes on in one of these, and nobody knows in which one.
    pub fn any_of(&mut self, node: NodeId, ways: Vec<BlockId>) {
        self.end(node, EndKind::Branch { test: None, ways });
    }

    // The end

    /// Sorts the blocks. Those that only lead to another one are left out. Every block that something
    /// leads to has to start and end, and [`Body::mistakes`] tells about the others.
    pub fn finish(self) -> Body {
        let BodyBuilder {
            root,
            mut blocks,
            started,
            names,
            mut values,
            ..
        } = self;
        let mut places = vec![None; blocks.len()];
        for (place, block) in started.iter().enumerate() {
            places[block.index()] = Some(place);
        }
        // For each block, the one that somebody really gets to. `None` if it never started.
        let mut real: Vec<Option<BlockId>> = vec![None; blocks.len()];
        for (place, &block) in started.iter().enumerate().rev() {
            let next = blocks[block.index()].leads_on_to();
            // The end of a loop leads back, and that one has to stay.
            let next = next.filter(|next| place > 0 && places[next.index()] > Some(place));
            real[block.index()] = match next {
                Some(next) => real[next.index()],
                None => Some(block),
            };
        }
        let kept = started
            .iter()
            .filter(|&&block| real[block.index()] == Some(block));
        let kept: Vec<BlockId> = kept.copied().collect();
        let mut numbers = vec![None; blocks.len()];
        for (number, block) in (0..).map(BlockId).zip(&kept) {
            numbers[block.index()] = Some(number);
        }
        let number = |to: BlockId| numbers[real[to.index()]?.index()];
        let mut unfinished = Vec::new();
        let blocks = kept.iter().map(|block| {
            let block = std::mem::take(&mut blocks[block.index()]);
            let end = block.end.unwrap_or_else(|| {
                unfinished.push(block.steps.last().map_or(root, |step| step.node));
                End {
                    node: root,
                    kind: EndKind::Never,
                }
            });
            if end.kind.ways().iter().any(|&to| number(to).is_none()) {
                unfinished.push(end.node);
            }
            Block {
                steps: block.steps,
                end: End {
                    kind: end.kind.renumbered(&number),
                    ..end
                },
            }
        });
        let blocks: Vec<Block> = blocks.collect();
        values.sort();
        values.dedup();
        Body {
            root,
            makers: makers(&blocks, names.len()),
            blocks,
            names,
            values,
            unfinished,
        }
    }
}

/// For each variable, the block and the step that made it. `None` if there are several.
fn makers(blocks: &[Block], count: usize) -> Vec<Option<(u32, u32)>> {
    let mut makers = vec![None; count];
    let mut has_several = vec![false; count];
    for (number, block) in (0..).zip(blocks) {
        for (place, step) in (0..).zip(&block.steps) {
            let Some(var) = step.kind.sets() else {
                continue;
            };
            has_several[var.index()] |= makers[var.index()].is_some();
            makers[var.index()] = Some((number, place));
        }
    }
    let all = makers.into_iter().zip(has_several);
    all.map(|(maker, has_several)| maker.filter(|_| !has_several))
        .collect()
}

impl Open {
    /// The next block, if this one does nothing else.
    fn leads_on_to(&self) -> Option<BlockId> {
        match self.end.as_ref()?.kind {
            EndKind::Goto(next) if self.steps.is_empty() => Some(next),
            _ => None,
        }
    }
}

impl EndKind {
    /// The same with other numbers.
    fn renumbered(self, number: &dyn Fn(BlockId) -> Option<BlockId>) -> Self {
        match self {
            EndKind::Goto(to) => number(to).map_or(EndKind::Never, EndKind::Goto),
            EndKind::Branch { test, ways } => {
                let mut ways: Vec<BlockId> = ways.into_iter().filter_map(number).collect();
                if test.is_none() {
                    let mut seen = HashSet::new();
                    ways.retain(|&to| seen.insert(to));
                }
                match ways[..] {
                    [only] => EndKind::Goto(only),
                    _ => EndKind::Branch { test, ways },
                }
            }
            EndKind::Leave { .. } | EndKind::Never => self,
        }
    }
}
