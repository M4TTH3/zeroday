//! In which order the code of a function can run.

use std::sync::OnceLock;

use crate::dominators::Dominators;
use crate::steps::{Body, Reader};
use crate::{ExitKind, Kind, NodeId, Place, Project, Tree};

/// The ways through a function, a closure or an `async` block.
///
/// Each piece of code in it has a point, where it is done. In `save(check(x))`, that is first
/// `x`, then `check(x)` and then `save(..)`. The names `check` and `save` have none, because
/// nothing runs there. A closure, an `async` block or a function in there is one piece, because
/// it can run at any time or never.
///
/// A condition such as `a && b` has two points, one for each answer, because what runs after it
/// is not the same.
#[derive(Debug)]
pub struct Order {
    /// What is done at each point. `None` for the start, for the end, and for places where ways
    /// meet.
    pub(crate) nodes: Vec<Option<NodeId>>,
    /// The points of each piece of code, sorted by code.
    pub(crate) points: Vec<(NodeId, u32)>,
    pub(crate) next: Arrows,
    pub(crate) before: Arrows,
    pub(crate) exits: Vec<(u32, NodeId, ExitKind)>,
    /// Sorted by point.
    pub(crate) answers: Vec<Answered>,
    /// Which of these answers each question has, sorted by question.
    pub(crate) questions: Vec<(NodeId, u32)>,
    pub(crate) dominators: OnceLock<Dominators>,
    /// See [`Order::values`].
    pub(crate) meets: OnceLock<Arrows>,
}

/// What a question has to say so that a way goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Answer {
    /// A part of a condition, the pattern of an arm, a `let` with an `else`, an `assert_eq!` or
    /// an `x?`. In `if x? { .. }`, there are two questions about the `x?`: if it goes well, and
    /// then if the value is true.
    pub question: NodeId,
    /// Whether it has to be true, to fit or to go well.
    pub is: bool,
    /// Whether this is only about an `x?` that had no error. Nobody asked what it gave.
    pub only_no_error: bool,
}

impl Answer {
    /// The answer to something that is true or false, or that fits or not.
    pub fn new(question: NodeId, is: bool) -> Self {
        Answer {
            question,
            is,
            only_no_error: false,
        }
    }
}

/// A point that a way only gets to with this answer.
#[derive(Debug)]
pub(crate) struct Answered {
    pub(crate) point: u32,
    pub(crate) answer: Answer,
    /// Whether the parts of the question do not say it already. For `a && b` they do if it is
    /// true, but nobody knows which one was false.
    pub(crate) is_new: bool,
}

/// Where the ways go from each point.
#[derive(Debug)]
pub(crate) struct Arrows {
    /// Where the ones of each point start in `to`, and at the end where they stop.
    starts: Vec<u32>,
    to: Vec<u32>,
}

/// What can run after some code.
#[derive(Debug, Default, PartialEq)]
pub struct After {
    /// The code, sorted by number.
    pub nodes: Vec<NodeId>,
    /// Where `stop` said yes first, on each way.
    pub stops: Vec<NodeId>,
    /// How the function can end, with the code that ends it.
    pub exits: Vec<(NodeId, ExitKind)>,
}

/// What somebody knows about the values in some code, for [`Order::after_if`].
pub trait Known {
    /// Whether this answer is still possible.
    fn can_be(&self, answer: Answer) -> bool;

    /// Whether this always panics, as `x.unwrap()` does if `x` is an error.
    fn panics(&self, code: NodeId) -> bool;
}

/// What can run before some code.
#[derive(Debug, Default, PartialEq)]
pub struct Before {
    /// The code, sorted by number.
    pub nodes: Vec<NodeId>,
    /// Whether one of the ways comes from the start of the function.
    pub from_start: bool,
}

/// The point where the function starts.
pub(crate) const START: u32 = 0;

impl Order {
    /// The point where the function starts, for [`Order::passed`].
    pub const START: u32 = START;

    /// Whether code runs on its own, and has an order of its own.
    pub fn is_root(kind: &Kind) -> bool {
        matches!(
            kind,
            Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. }
        )
    }

    /// The function, closure or `async` block that some code belongs to. `None` for code that
    /// does not run with it, such as the value of a `const` in a function.
    pub fn root_of(tree: &Tree, node: NodeId) -> Option<NodeId> {
        let mut around = tree.around(node);
        let first = around.find(|&id| {
            let kind = tree.kind(id);
            is_one_piece(kind) && !matches!(kind, Kind::NamedType { .. })
        })?;
        Self::is_root(tree.kind(first)).then_some(first)
    }

    /// Reads a function, closure or `async` block. Empty if nobody can turn its language into core
    /// steps.
    pub fn of(project: &Project, root: Place) -> Self {
        let tree = &project.file(root.file).tree;
        let language = tree.language();
        let body = language.and_then(|language| language.body(project, root, Reader::Order));
        Self::of_steps(tree, &body.unwrap_or_else(|| Body::empty(root.node)))
    }

    /// How many points and arrows it has, as a measure for how much memory it takes.
    pub fn len(&self) -> usize {
        self.nodes.len() + self.next.to.len()
    }

    /// Whether there is nothing in it, as for a function without a body.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    /// All ways that start after some code, or at the start of the function if this is the
    /// function itself. A way ends where `stop` says so. That code is not a part of it. `None`
    /// if the code is not in this function.
    pub fn after(&self, tree: &Tree, from: NodeId, stop: &dyn Fn(NodeId) -> bool) -> Option<After> {
        self.after_unless(tree, from, stop, &|_| false)
    }

    /// The same without the ways that need one of the answers that `never` says yes to.
    pub(crate) fn after_unless(
        &self,
        tree: &Tree,
        from: NodeId,
        stop: &dyn Fn(NodeId) -> bool,
        never: &dyn Fn(Answer) -> bool,
    ) -> Option<After> {
        let (_, from) = self.piece(tree, from)?;
        let from = from.iter().map(|&(_, point)| point).collect();
        let closed = self.answers.iter().filter(|one| never(one.answer));
        let closed: Vec<usize> = closed.map(|one| one.point as usize).collect();
        let mut way = self.no_way();
        for &point in &closed {
            way.seen[point] = true;
        }
        let mut way = self.walk(from, stop, &self.next, way);
        for point in closed {
            way.seen[point] = false;
        }
        Some(self.after_way(way, |_, _| true))
    }

    /// The same, but only the ways that fit to what is known about the value of `from`.
    ///
    /// In a loop, `from` can run again. Then it can give something else, so nothing is known in the
    /// next round. The second part is what runs from there on.
    pub fn after_if(
        &self,
        tree: &Tree,
        from: NodeId,
        known: &dyn Known,
        stop: &dyn Fn(NodeId) -> bool,
    ) -> Option<[After; 2]> {
        let mut way = self.no_way();
        let mut todo = self.points_if(tree, from, known)?;
        let first = todo.iter().copied().min().unwrap_or(START);
        let mut next_round = Vec::new();
        let mut panics = Vec::new();
        while let Some(at) = todo.pop() {
            for &to in self.next.from(at) {
                // Only a loop leads back.
                if to <= first {
                    next_round.push(to);
                    continue;
                }
                let is_possible = self.answer_at(to).is_none_or(|answer| known.can_be(answer));
                if !is_possible || !way.go_to(to, self.nodes[to as usize], stop) {
                    continue;
                }
                match self.nodes[to as usize].filter(|&node| known.panics(node)) {
                    Some(node) => panics.push((node, ExitKind::Panic)),
                    None => todo.push(to),
                }
            }
        }
        // After `x?` with an `Ok`, the function goes on.
        let can_leave = |node, kind| {
            let is_question = matches!(tree.kind(node), Kind::OrReturn { .. });
            let answer = Answer {
                only_no_error: true,
                ..Answer::new(node, false)
            };
            !is_question || kind == ExitKind::End || known.can_be(answer)
        };
        let mut after = self.after_way(way.sorted(), can_leave);
        after.exits.extend(panics);
        let next_round = self.walk(next_round, stop, &self.next, self.no_way());
        Some([after, self.after_way(next_round, |_, _| true)])
    }

    /// Whether something in this function depends on what this code says, as on the `x` in `if x`.
    pub fn is_asked(&self, node: NodeId) -> bool {
        [true, false].map(|is| self.answer_to(Answer::new(node, is)).is_some()) != [false, false]
    }

    fn answer_to(&self, answer: Answer) -> Option<&Answered> {
        let first = self
            .questions
            .partition_point(|&(node, _)| node < answer.question);
        let own = self.questions[first..].iter();
        let mut own = own.take_while(|&&(node, _)| node == answer.question);
        own.find_map(|&(_, number)| {
            let answered = &self.answers[number as usize];
            (answered.answer == answer).then_some(answered)
        })
    }

    /// Where the ways after some code start, if we know something about its value. A condition has
    /// a point for each answer.
    fn points_if(&self, tree: &Tree, from: NodeId, known: &dyn Known) -> Option<Vec<u32>> {
        let answers = self.answers.iter();
        let own = answers.filter(|one| one.answer == Answer::new(from, one.answer.is));
        let (possible, others): (Vec<&Answered>, Vec<_>) =
            own.partition(|one| known.can_be(one.answer));
        if !possible.is_empty() || !others.is_empty() {
            return Some(possible.into_iter().map(|one| one.point).collect());
        }
        let (_, points) = self.piece(tree, from)?;
        Some(points.iter().map(|&(_, point)| point).collect())
    }

    /// What is on a way, with the exits where `can_leave` says yes.
    fn after_way(&self, way: Way, can_leave: impl Fn(NodeId, ExitKind) -> bool) -> After {
        let exits = self.exits.iter();
        let exits =
            exits.filter(|&&(point, node, kind)| way.seen[point as usize] && can_leave(node, kind));
        After {
            exits: exits.map(|&(_, node, kind)| (node, kind)).collect(),
            nodes: way.nodes,
            stops: way.stops,
        }
    }

    /// The answer that a way needs to get to a point.
    fn answer_at(&self, point: u32) -> Option<Answer> {
        let index = self.answers.binary_search_by_key(&point, |one| one.point);
        index.ok().map(|index| self.answers[index].answer)
    }

    /// Every answer that belongs to a point, and whether its parts do not say it already.
    pub(crate) fn answers_at(&self, point: u32) -> impl Iterator<Item = (Answer, bool)> {
        let first = self.answers.partition_point(|one| one.point < point);
        let own = self.answers[first..].iter();
        let own = own.take_while(move |one| one.point == point);
        own.map(|one| (one.answer, one.is_new))
    }

    /// All ways that lead to some code. They go back until `stop` says so. `None` if nothing
    /// leads there, because it is the function itself or not in it.
    pub fn before(&self, tree: &Tree, to: NodeId, stop: &dyn Fn(NodeId) -> bool) -> Option<Before> {
        let (_, to) = self.piece(tree, to)?;
        if to[0].1 == START {
            return None;
        }
        let to = to.iter().map(|&(_, point)| point).collect();
        let way = self.walk(to, stop, &self.before, self.no_way());
        Some(Before {
            from_start: way.seen[START as usize],
            nodes: way.nodes,
        })
    }

    /// The answers that are needed to get to some code, in the order of the questions. It only
    /// has those that every way needs. For the `x` in `if a || b { x }`, that is `a || b`, but
    /// not `a`. Empty for code that never runs, or that is not in this function.
    pub fn answers_for(&self, tree: &Tree, to: NodeId) -> Vec<Answer> {
        let points = self.piece(tree, to).map_or(&[][..], |(_, points)| points);
        self.answers_before(points.iter().map(|&(_, point)| point))
    }

    /// The same for the ways where this code is true, or where it is false. For a true `a && b`,
    /// that is what is needed to get there, and then `a` and `b`.
    pub fn answers_if(&self, tree: &Tree, node: NodeId, is: bool) -> Vec<Answer> {
        let answer = Answer::new(node, is);
        match self.answer_to(answer) {
            Some(answered) => self.answers_before(std::iter::once(answered.point)),
            // It is only a value, so nobody asked.
            None => {
                let mut all = self.answers_for(tree, node);
                all.push(answer);
                all
            }
        }
    }

    /// Every answer in this function, with the point that a way only gets to with it. If the parts of
    /// a question say it already, as for a true `a && b`, only those are there.
    pub fn answers(&self) -> impl Iterator<Item = (u32, Answer)> {
        let answers = self.answers.iter().filter(|answered| answered.is_new);
        answers.map(|answered| (answered.point, answered.answer))
    }

    /// What this code being true or false says about its parts. For a true `a && b`, that is `a` and
    /// `b`. This is [`Order::answers_if`] without what is needed to get to the code.
    pub fn answers_in(&self, node: NodeId, is: bool) -> Vec<Answer> {
        let points = [is, !is].map(|is| self.answer_to(Answer::new(node, is)));
        let [Some(own), Some(other)] = points.map(|answered| Some(answered?.point)) else {
            return vec![Answer::new(node, is)];
        };
        // The last thing that ran before the two answers went different ways.
        let start = self.dominators().last_of([own, other].into_iter());
        if start == Some(own) {
            return vec![Answer::new(node, is)];
        }
        let points = self.on_the_way(std::iter::once(own));
        self.new_answers(points.take_while(|&point| Some(point) != start))
    }

    /// Everything that always ran before some code, from the last one to the first. It is empty for
    /// code that never runs, or that is not in this function.
    pub fn always_before(&self, tree: &Tree, to: NodeId) -> Vec<NodeId> {
        let points = self.piece(tree, to).map_or(&[][..], |(_, points)| points);
        let on_the_way = self.on_the_way(points.iter().map(|&(_, point)| point));
        let nodes = on_the_way.filter_map(|point| self.nodes[point as usize]);
        nodes.filter(|&node| node != to).collect()
    }

    /// The points that no way to one of these can avoid, from the last to the first.
    pub(crate) fn on_the_way(
        &self,
        points: impl Iterator<Item = u32>,
    ) -> impl Iterator<Item = u32> {
        self.dominators().before_all(points)
    }

    pub(crate) fn dominators(&self) -> &Dominators {
        let find = || Dominators::of(&self.next, &self.before);
        self.dominators.get_or_init(find)
    }

    fn answers_before(&self, points: impl Iterator<Item = u32>) -> Vec<Answer> {
        self.new_answers(self.on_the_way(points))
    }

    /// The answers at some points, which start with the last one.
    fn new_answers(&self, points: impl Iterator<Item = u32>) -> Vec<Answer> {
        let answers = points.filter_map(|point| {
            let index = self.answers.binary_search_by_key(&point, |one| one.point);
            let answered = &self.answers[index.ok()?];
            answered.is_new.then_some(answered.answer)
        });
        let mut answers: Vec<Answer> = answers.collect();
        answers.reverse();
        answers
    }

    /// Whether `wanted` says yes to something on every way from the start to some code. Not for
    /// the function itself, or for code that is not in it.
    ///
    /// The arguments of a call run before it. But a block or an `if` starts before what is in it,
    /// so that does not count for these.
    pub fn is_always_after(
        &self,
        tree: &Tree,
        to: NodeId,
        wanted: &dyn Fn(NodeId) -> bool,
    ) -> bool {
        let points = self.piece(tree, to).map_or(&[][..], |(_, points)| points);
        if points.first().is_none_or(|&(_, point)| point == START) {
            return false;
        }
        let starts_first = matches!(
            tree.kind(to),
            Kind::Block { .. }
                | Kind::If { .. }
                | Kind::Match { .. }
                | Kind::Loop { .. }
                | Kind::While { .. }
                | Kind::For { .. }
        );
        let mut seen = vec![false; self.nodes.len()];
        let mut todo: Vec<u32> = points.iter().map(|&(_, point)| point).collect();
        if starts_first {
            // Only what comes from outside is before it.
            let inside = tree.inside(to).flat_map(|node| self.points_of(node));
            todo.extend(inside.map(|&(_, point)| point));
            for &point in &todo {
                seen[point as usize] = true;
            }
        }
        while let Some(at) = todo.pop() {
            for &from in self.before.from(at) {
                // One way without it is enough, so there is no need to look at the others.
                if from == START {
                    return false;
                }
                let is_new = !std::mem::replace(&mut seen[from as usize], true);
                if is_new && !self.nodes[from as usize].is_some_and(wanted) {
                    todo.push(from);
                }
            }
        }
        true
    }

    /// How the function can end, with the code that ends it.
    pub(crate) fn exits(&self) -> impl Iterator<Item = (NodeId, ExitKind)> + '_ {
        self.exits.iter().map(|&(_, node, kind)| (node, kind))
    }

    /// Whether some code is in this function and can run.
    pub(crate) fn is_reached(&self, node: NodeId) -> bool {
        let is_reached = |&(_, point): &(_, u32)| !self.before.from(point).is_empty();
        self.points_of(node).iter().any(is_reached)
    }

    /// Whether the function can get past some code. Not if the code always ends with something
    /// like `return` or `break`, or if it never runs.
    pub fn is_passed(&self, tree: &Tree, node: NodeId) -> bool {
        let is_passed = |&(_, point): &(_, u32)| {
            let is_reached = point == START || !self.before.from(point).is_empty();
            is_reached && !self.next.from(point).is_empty()
        };
        let is_jump = |node| matches!(tree.kind(node), Kind::Break { .. } | Kind::Continue { .. });
        let piece = self.piece(tree, node);
        piece.is_some_and(|(node, points)| !is_jump(node) && points.iter().any(is_passed))
    }

    /// The piece that some code belongs to. That is mostly the code itself. A type or a name does
    /// not run, so it belongs to what is around it.
    pub fn piece_of(&self, tree: &Tree, node: NodeId) -> Option<NodeId> {
        self.piece(tree, node).map(|(piece, _)| piece)
    }

    /// The same, with its points.
    pub(crate) fn piece(&self, tree: &Tree, node: NodeId) -> Option<(NodeId, &[(NodeId, u32)])> {
        let mut around = std::iter::once(node).chain(tree.around(node));
        around.find_map(|node| {
            let points = self.points_of(node);
            (!points.is_empty()).then_some((node, points))
        })
    }

    pub(crate) fn points_of(&self, node: NodeId) -> &[(NodeId, u32)] {
        let first = self.points.partition_point(|&(other, _)| other < node);
        let own = self.points[first..].iter();
        let count = own.take_while(|&&(other, _)| other == node).count();
        &self.points[first..first + count]
    }

    /// The start of a way that has nothing yet.
    fn no_way(&self) -> Way {
        Way {
            seen: vec![false; self.nodes.len()],
            nodes: Vec::new(),
            stops: Vec::new(),
        }
    }

    /// Follows arrows until `stop` says yes, but not to a point that `way` already has.
    fn walk(
        &self,
        from: Vec<u32>,
        stop: &dyn Fn(NodeId) -> bool,
        arrows: &Arrows,
        mut way: Way,
    ) -> Way {
        let mut todo = from;
        while let Some(at) = todo.pop() {
            let next = arrows.from(at).iter().copied();
            todo.extend(next.filter(|&to| way.go_to(to, self.nodes[to as usize], stop)));
        }
        way.sorted()
    }
}

/// Where arrows lead.
struct Way {
    /// For each point, whether it is on the way.
    seen: Vec<bool>,
    /// The code there, sorted by number.
    nodes: Vec<NodeId>,
    /// Where it stopped, sorted too.
    stops: Vec<NodeId>,
}

impl Way {
    /// Goes to a point with this code. Whether that is new, and `stop` did not say yes.
    fn go_to(&mut self, to: u32, node: Option<NodeId>, stop: &dyn Fn(NodeId) -> bool) -> bool {
        if self.seen[to as usize] {
            return false;
        }
        if let Some(node) = node.filter(|&node| stop(node)) {
            self.stops.push(node);
            return false;
        }
        self.nodes.extend(node);
        self.seen[to as usize] = true;
        true
    }

    fn sorted(mut self) -> Self {
        for nodes in [&mut self.nodes, &mut self.stops] {
            nodes.sort_unstable();
            nodes.dedup();
        }
        self
    }
}

impl Arrows {
    /// Sorts arrows by where they start.
    pub(crate) fn new(points: usize, all: impl Iterator<Item = (u32, u32)> + Clone) -> Self {
        let mut starts = vec![0; points + 1];
        for (from, _) in all.clone() {
            starts[from as usize + 1] += 1;
        }
        for point in 0..points {
            starts[point + 1] += starts[point];
        }
        let mut free = starts.clone();
        let mut to = vec![0; starts[points] as usize];
        for (from, target) in all {
            let place = &mut free[from as usize];
            to[*place as usize] = target;
            *place += 1;
        }
        Arrows { starts, to }
    }

    /// How many points there are.
    pub(crate) fn len(&self) -> usize {
        self.starts.len() - 1
    }

    pub(crate) fn from(&self, point: u32) -> &[u32] {
        let point = point as usize;
        &self.to[self.starts[point] as usize..self.starts[point + 1] as usize]
    }
}

/// Code that does not run here, or where it does not matter in which order. What is in a
/// `macro_rules` runs where somebody uses it.
fn is_one_piece(kind: &Kind) -> bool {
    Order::is_root(kind)
        || matches!(
            kind,
            Kind::Module { .. }
                | Kind::Import { .. }
                | Kind::TypeDef { .. }
                | Kind::TypeAlias { .. }
                | Kind::Interface { .. }
                | Kind::Impl { .. }
                | Kind::Global { .. }
                | Kind::Attribute { .. }
                | Kind::NamedType { .. }
                | Kind::Other {
                    name: "macro_rules",
                    ..
                }
        )
}
