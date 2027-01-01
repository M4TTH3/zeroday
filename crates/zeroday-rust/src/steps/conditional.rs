//! Code that is not in every build, because it has a `#[cfg]`, and code that may not run.

use zeroday_ast::steps::{BlockId, Const, Difference, EndKind, StepKind, Var};
use zeroday_ast::{Kind, NodeId, together};

use super::Cutter;

impl Cutter<'_> {
    /// Whether some builds do not have this code. An arm of a `match` is not meant here, because
    /// then it is another one.
    pub(super) fn can_be_missing(&self, node: NodeId) -> bool {
        let is_arm = matches!(self.tree.kind(node), Kind::Arm { .. });
        let is_missing = self.tree.is_conditional(node) && !is_arm || self.is_optional(node);
        is_missing && self.sees(Difference::MissingPart)
    }

    fn is_optional(&self, node: NodeId) -> bool {
        let span = self.tree.node(node).span;
        let count = self
            .optional
            .partition_point(|part| part.start <= span.start);
        let last = self.optional[..count].last();
        last.is_some_and(|part| span.end <= part.end)
    }

    /// Adds code that some builds do not have.
    pub(super) fn conditional(
        &mut self,
        node: NodeId,
        add: impl FnOnce(&mut Self) -> Option<Var>,
    ) -> Option<Var> {
        self.declare(node);
        let found = self.maybe(node, |cutter| add(cutter).into_iter().collect());
        found.first().copied()
    }

    /// Adds code that may not run. Without it, its values are nothing.
    pub(super) fn maybe(
        &mut self,
        node: NodeId,
        add: impl FnOnce(&mut Self) -> Box<[Var]>,
    ) -> Box<[Var]> {
        let (run, skip, after) = (self.out.block(), self.out.block(), self.out.block());
        self.out.any_of(node, vec![skip, run]);
        self.out.start(run);
        let values = add(self);
        self.out.goto(node, after);
        self.out.start(skip);
        values
            .iter()
            .for_each(|&value| self.set_nothing(node, value));
        self.out.goto(node, after);
        self.out.start(after);
        values
    }

    /// For `#[cfg(unix)] let a = 1;`, the `a` is nothing in all other builds.
    pub(super) fn declare(&mut self, node: NodeId) {
        let (Kind::Let { pattern, .. } | Kind::Param { pattern, .. }) = *self.tree.kind(node)
        else {
            return;
        };
        self.declare_names(node, pattern);
    }

    /// Everything in a pattern is nothing, until it gets a value.
    pub(super) fn declare_names(&mut self, node: NodeId, pattern: NodeId) {
        for name in self.tree.inside(pattern) {
            let Some(variable) = self.file.names.variable(name) else {
                continue;
            };
            let first = self.file.names.first_version(variable);
            if !self.out.is_known(first) {
                let var = self.out.named(first);
                self.set_nothing(node, var);
            }
        }
    }

    /// A block that ends with `#[cfg(unix)] { a } #[cfg(not(unix))] { b }` gives one of the two. This
    /// makes a variable for both of them.
    pub(super) fn one_of_the_last(
        &mut self,
        block: NodeId,
        lines: &[NodeId],
        value: Option<NodeId>,
    ) -> Option<Var> {
        let tree = self.tree;
        let value = value.filter(|&value| tree.is_conditional(value))?;
        let gives = |&line: &NodeId| {
            let end = tree.node(line).span.end as usize;
            tree.is_conditional(line) && !tree.source()[end..].trim_start().starts_with(';')
        };
        let others = lines.iter().rev().copied().take_while(gives);
        let others: Vec<NodeId> = others.collect();
        if others.is_empty() {
            return None;
        }
        let to = self.out.var();
        self.set_nothing(block, to);
        let all = others.into_iter().chain([value]);
        self.last_lines.extend(all.map(|line| (line, to)));
        Some(to)
    }

    /// Some lines of code. For `#[cfg(unix)] a(); #[cfg(not(unix))] b();`, one of them runs. `add`
    /// adds the steps of a line without others.
    pub(super) fn one_after_another(
        &mut self,
        all: &[NodeId],
        add: fn(&mut Self, NodeId) -> Option<Var>,
    ) -> Vec<Option<Var>> {
        let tree = self.tree;
        let is_conditional = |&node: &NodeId| tree.is_conditional(node);
        let mut values = Vec::with_capacity(all.len());
        if !self.sees(Difference::OneOfSeveral) {
            values.extend(all.iter().map(|node| match is_conditional(node) {
                true => self.conditional(*node, |cutter| add(cutter, *node)),
                false => add(self, *node),
            }));
            return values;
        }
        for run in all.chunk_by(|one, next| is_conditional(one) && is_conditional(next)) {
            match together(tree, run) {
                Some(after) => values.extend(self.group(run, &after)),
                None => values.extend(run.iter().map(|&node| add(self, node))),
            }
        }
        values
    }

    /// `after` says which pieces each one can come after, see [`together`].
    fn group(&mut self, pieces: &[NodeId], after: &[Vec<usize>]) -> Vec<Option<Var>> {
        pieces.iter().for_each(|&piece| self.declare(piece));
        let results = pieces.iter().map(|&piece| {
            let value = Const::Nothing;
            self.made(piece, |to| StepKind::Const { to, value })
        });
        let results: Vec<Var> = results.collect();
        // The last one is for the code after all of them.
        let blocks: Vec<BlockId> = after.iter().map(|_| self.out.block()).collect();
        let next = |last: usize| {
            let next = blocks.iter().zip(after);
            let next = next.filter(|(_, after)| after.contains(&last));
            let ways: Vec<BlockId> = next.map(|(&block, _)| block).collect();
            match ways[..] {
                [] => EndKind::Never,
                [only] => EndKind::Goto(only),
                _ => EndKind::Branch { test: None, ways },
            }
        };
        self.out.end(pieces[0], next(0));
        let mut values = Vec::new();
        for (number, &piece) in pieces.iter().enumerate() {
            self.out.start(blocks[number]);
            let value = self.value_always(piece);
            values.push(value.map(|from| {
                let to = results[number];
                let from = from.into();
                self.out.made(piece, StepKind::Copy { to, from });
                to
            }));
            self.out.end(piece, next(number + 1));
        }
        self.out.start(blocks[pieces.len()]);
        values
    }
}
