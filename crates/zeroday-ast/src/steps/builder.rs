//! Puts a [`Body`] together, one step after another.

use std::collections::HashMap;

use super::{Block, BlockId, Body, Difference, End, EndKind, Mark, Step, StepKind, Var};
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
}

/// A block that can still get more steps.
#[derive(Debug, Default)]
struct Open {
    steps: Vec<Step>,
    end: Option<End>,
    only: Option<Difference>,
    /// Whether some way from the start leads here.
    is_reached: bool,
}

impl BodyBuilder {
    /// An empty one. The first block has started.
    pub fn new(root: NodeId) -> Self {
        let first = Open {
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

    /// Notes which variable has the value of some code.
    pub fn has_value(&mut self, code: NodeId, var: Var) {
        self.values.push((code, var));
    }

    /// The variable that has the value of some code. Asks for the last ones first.
    pub fn value_of(&self, code: NodeId) -> Option<Var> {
        let known = self.values.iter().rfind(|(node, _)| *node == code);
        known.map(|&(_, var)| var)
    }

    // Blocks

    /// A block that starts later. Something has to lead to it first.
    pub fn block(&mut self) -> BlockId {
        self.blocks.push(Open::default());
        BlockId(self.blocks.len() as u32 - 1)
    }

    /// The same for a block that only some see.
    pub fn block_only(&mut self, why: Difference) -> BlockId {
        let block = self.block();
        self.blocks[block.index()].only = Some(why);
        block
    }

    /// The block that gets the next step.
    pub fn current(&self) -> BlockId {
        self.current
    }

    /// Starts a block.
    pub fn start(&mut self, block: BlockId) {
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

    /// Adds a step that somebody wrote.
    pub fn written(&mut self, node: NodeId, kind: StepKind) {
        self.step(node, true, kind);
    }

    /// Adds a step that we need on the way.
    pub fn made(&mut self, node: NodeId, kind: StepKind) {
        self.step(node, false, kind);
    }

    /// Says that some code is done.
    pub fn done(&mut self, node: NodeId) {
        self.written(node, StepKind::Mark(Mark::Done));
    }

    fn step(&mut self, node: NodeId, is_written: bool, kind: StepKind) {
        let block = &mut self.blocks[self.current.index()];
        debug_assert!(block.end.is_none(), "nothing comes after the end");
        block.steps.push(Step {
            node,
            is_written,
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

    /// Sorts the blocks. Those that never started are left out, and so are those that only lead to
    /// another one.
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
        let blocks = kept.iter().map(|block| {
            let block = std::mem::take(&mut blocks[block.index()]);
            let end = block.end.unwrap_or(End {
                node: root,
                kind: EndKind::Never,
            });
            Block {
                steps: block.steps,
                end: End {
                    kind: end.kind.renumbered(&number),
                    ..end
                },
                only: block.only,
            }
        });
        let blocks = blocks.collect();
        // The last one counts.
        values.reverse();
        values.sort_by_key(|&(node, _)| node);
        values.dedup_by_key(|&mut (node, _)| node);
        Body {
            root,
            blocks,
            names,
            values,
        }
    }
}

impl Open {
    /// The next block, if this one does nothing else.
    fn leads_on_to(&self) -> Option<BlockId> {
        match self.end.as_ref()?.kind {
            EndKind::Goto(next) if self.steps.is_empty() && self.only.is_none() => Some(next),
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
                    ways.sort_unstable();
                    ways.dedup();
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
