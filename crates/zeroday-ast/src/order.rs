//! In which order the code of a function can run.

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::dominators::Dominators;
use crate::leaving::{Leaving, LeavingMacros};
use crate::{
    ExitKind, Kind, Literal, NodeId, Place, Project, Span, Tree, ends, macro_name, together,
};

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
    answers: Vec<Answered>,
    /// Which of these answers each question has, sorted by question.
    questions: Vec<(NodeId, u32)>,
    dominators: OnceLock<Dominators>,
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
struct Answered {
    point: u32,
    answer: Answer,
    /// Whether the parts of the question do not say it already. For `a && b` they do if it is
    /// true, but nobody knows which one was false.
    is_new: bool,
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
            Builder::is_one_piece(kind) && !matches!(kind, Kind::NamedType { .. })
        })?;
        Self::is_root(tree.kind(first)).then_some(first)
    }

    /// Reads a function, closure or `async` block.
    pub fn of(project: &Project, root: Place) -> Self {
        let mut builder = Builder::new(project, project.leaving_macros(), root);
        builder.run();
        builder.finish()
    }

    /// How a rule of a `macro_rules` can leave the code that uses it. This is what it turns into,
    /// and `macros` are the others that we already know. What is in `optional` does not have to be
    /// there, as in `$( return $x; )?`. These parts are in order, and none is in another one.
    pub(crate) fn leaving(
        project: &Project,
        macros: &LeavingMacros,
        definition: Place,
        rule: &[NodeId],
        optional: &[Span],
    ) -> Leaving {
        let mut builder = Builder::new(project, macros, definition);
        builder.optional = optional;
        builder.plan(rule.iter().copied().map(Todo::Visit).collect());
        builder.work();
        let mut exits: Vec<ExitKind> = builder.exits.iter().map(|&(.., kind)| kind).collect();
        exits.sort_unstable();
        exits.dedup();
        Leaving {
            exits,
            goes_on: !builder.current.is_empty(),
            has_break: builder.has_break,
            has_continue: builder.has_continue,
        }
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

/// What to do next. Code can be nested very deeply, so this does not call itself.
enum Todo {
    Visit(NodeId),
    /// The same for code that is there for sure, also with a `#[cfg]`.
    Always(NodeId),
    /// The code in it is read, so it is done now.
    Done(NodeId),
    /// Reads a condition. After that, the current ways are those where it is true, and the last
    /// saved place has those where it is false.
    Test(NodeId),
    /// The parts of a condition such as `a && b` are read, and it is done with both answers. The
    /// ways are the same as after `Test`.
    Tested(NodeId),
    /// The same if it is only a value here. It is done later, where these ways meet.
    Valued(NodeId),
    /// The same for a question without parts.
    Asked(NodeId),
    /// Something else that is not true, as in `assert!(x)`, ends the function.
    Fail(NodeId, ExitKind),
    /// Remembers where we are, to go on from there on another way.
    Save,
    /// Goes back to the last saved place, and saves this one instead.
    Swap,
    /// The ways from the last saved place meet the current ones.
    Meet,
    /// Goes on from the last saved place only.
    Back,
    /// The two last saved places are one from now on.
    Join,
    /// Saves a place that nothing leads to.
    Never,
    /// The start of a loop, of a block with a label, or of a `select!`.
    Open(NodeId),
    /// One branch of a `select!` waited for its value. The others can still do that.
    Again,
    /// This branch of a `select!` is done.
    Leave,
    /// The end of it. Goes on after it.
    Close,
    /// The start of several pieces with a `#[cfg]`, see [`together`].
    Group,
    /// The next one of them, and after which ones it can come.
    Part(NodeId, Vec<usize>),
    /// This one is done.
    PartDone,
    /// The end of all, and which ones can be the last.
    Ungroup(Vec<usize>),
}

/// Something that has more than one round, or that `break` can leave.
struct Frame {
    node: NodeId,
    /// Where the next round starts.
    again: Option<u32>,
    /// The points that leave it.
    leaves: Vec<u32>,
}

struct Builder<'a> {
    project: &'a Project,
    macros: &'a LeavingMacros,
    root: Place,
    tree: &'a Tree,
    nodes: Vec<Option<NodeId>>,
    points: Vec<(NodeId, u32)>,
    arrows: Vec<(u32, u32)>,
    exits: Vec<(u32, NodeId, ExitKind)>,
    answers: Vec<Answered>,
    /// The code that gives the result, sorted.
    last: Vec<NodeId>,
    /// The same for a `return` with several branches, as in `return match x { .. }`.
    returned: HashSet<NodeId>,
    /// Whether there is a `break` or `continue` for a loop that is not in here.
    has_break: bool,
    has_continue: bool,
    /// See [`Order::leaving`].
    optional: &'a [Span],
    /// The points that lead to the next one. Empty after a `return`.
    current: Vec<u32>,
    saved: Vec<Vec<u32>>,
    frames: Vec<Frame>,
    /// Where each part of a group ends. The first one is where the group starts.
    groups: Vec<Vec<Vec<u32>>>,
    todo: Vec<Todo>,
}

impl<'a> Builder<'a> {
    fn new(project: &'a Project, macros: &'a LeavingMacros, root: Place) -> Self {
        Builder {
            macros,
            project,
            root,
            tree: &project.file(root.file).tree,
            nodes: vec![None],
            points: vec![(root.node, START)],
            arrows: Vec::new(),
            exits: Vec::new(),
            answers: Vec::new(),
            last: Vec::new(),
            current: vec![START],
            saved: Vec::new(),
            frames: Vec::new(),
            groups: Vec::new(),
            todo: Vec::new(),
            returned: HashSet::new(),
            has_break: false,
            has_continue: false,
            optional: &[],
        }
    }

    fn run(&mut self) {
        let (params, body) = match self.tree.kind(self.root.node) {
            Kind::Function { params, body, .. } => (&params[..], *body),
            Kind::Closure { params, body, .. } => (&params[..], Some(*body)),
            Kind::Async { body } => (&[][..], Some(*body)),
            _ => return,
        };
        self.last = body.map_or_else(Vec::new, |body| self.last_values(body));
        self.last.sort_unstable();
        let all = params.iter().copied().chain(body);
        self.plan(all.map(Todo::Visit).collect());
        self.work();
    }

    fn work(&mut self) {
        while let Some(todo) = self.todo.pop() {
            self.act(todo);
        }
    }

    fn finish(mut self) -> Order {
        self.points.sort_unstable();
        let count = self.nodes.len();
        let questions = (0..).zip(&self.answers);
        let questions = questions.map(|(number, one)| (one.answer.question, number));
        let mut questions: Vec<(NodeId, u32)> = questions.collect();
        questions.sort_unstable();
        let back = self.arrows.iter().map(|&(from, to)| (to, from));
        Order {
            next: Arrows::new(count, self.arrows.iter().copied()),
            before: Arrows::new(count, back),
            nodes: self.nodes,
            points: self.points,
            exits: self.exits,
            answers: self.answers,
            questions,
            dominators: OnceLock::new(),
            meets: OnceLock::new(),
        }
    }

    /// Does these things next, the first one first.
    fn plan(&mut self, all: Vec<Todo>) {
        self.todo.extend(all.into_iter().rev());
    }

    fn act(&mut self, todo: Todo) {
        match todo {
            Todo::Visit(node) => self.visit(node),
            Todo::Always(node) => self.visit_always(node),
            Todo::Done(node) => self.done(node),
            Todo::Test(node) => self.test(node),
            Todo::Tested(node) => self.answer_both(node, Some(node), true),
            Todo::Valued(node) => self.answer_both(node, None, true),
            Todo::Asked(node) => self.answer_both(node, None, false),
            Todo::Fail(node, kind) => {
                let point = self.add_point(Some(node));
                self.points.push((node, point));
                self.leave(point, node, kind, true);
            }
            Todo::Save => self.saved.push(self.current.clone()),
            Todo::Swap => self.swap(),
            Todo::Meet => {
                let saved = self.saved.pop().unwrap_or_default();
                self.add(saved);
            }
            Todo::Back => self.current = self.saved.pop().unwrap_or_default(),
            Todo::Join => {
                let last = self.saved.pop().unwrap_or_default();
                self.swap();
                self.add(last);
                self.swap();
            }
            Todo::Never => self.saved.push(Vec::new()),
            Todo::Again => {
                if let Some(again) = self.frames.last().and_then(|frame| frame.again) {
                    self.lead_to(again);
                }
            }
            Todo::Leave => {
                let here = std::mem::take(&mut self.current);
                if let Some(frame) = self.frames.last_mut() {
                    frame.leaves.extend(here);
                }
            }
            Todo::Open(node) => {
                let is_block = matches!(self.tree.kind(node), Kind::Block { .. });
                let again = (!is_block).then(|| self.add_point(None));
                self.frames.push(Frame {
                    node,
                    again,
                    leaves: Vec::new(),
                });
            }
            Todo::Close => {
                if let Some(frame) = self.frames.pop() {
                    if let Some(again) = frame.again {
                        self.lead_to(again);
                        self.current.clear();
                    }
                    self.add(frame.leaves);
                }
            }
            Todo::Group => {
                let start = std::mem::take(&mut self.current);
                self.groups.push(vec![start]);
            }
            Todo::Part(node, after) => {
                self.go_on_after(&after);
                self.plan(vec![Todo::Always(node), Todo::PartDone]);
            }
            Todo::PartDone => {
                let end = std::mem::take(&mut self.current);
                if let Some(group) = self.groups.last_mut() {
                    group.push(end);
                }
            }
            Todo::Ungroup(after) => {
                self.go_on_after(&after);
                self.groups.pop();
            }
        }
    }

    /// A question is true on the current ways, and false on those from the last saved place.
    fn answer_both(&mut self, question: NodeId, node: Option<NodeId>, has_parts: bool) {
        for is in [true, false] {
            // If there is only one way here, and it comes from the answer of a part, that says it.
            let is_known = has_parts && self.is_after_answer();
            let point = self.add_point(node);
            self.points.extend(node.map(|node| (node, point)));
            self.answer(point, Answer::new(question, is), !is_known);
            self.swap();
        }
    }

    fn answer(&mut self, point: u32, answer: Answer, is_new: bool) {
        self.answers.push(Answered {
            point,
            answer,
            is_new,
        });
    }

    fn is_after_answer(&self) -> bool {
        let [point] = self.current[..] else {
            return false;
        };
        let found = self.answers.binary_search_by_key(&point, |one| one.point);
        found.is_ok()
    }

    /// Goes on where some parts of a group end.
    fn go_on_after(&mut self, parts: &[usize]) {
        let group = self.groups.last();
        let ends = parts.iter().filter_map(|&part| group?.get(part));
        let ends = ends.flatten().copied().collect();
        self.current.clear();
        self.add(ends);
    }

    /// Goes on with the ways that were put aside, and puts the current ones aside.
    fn swap(&mut self) {
        if let Some(saved) = self.saved.last_mut() {
            std::mem::swap(saved, &mut self.current);
        }
    }

    /// Other ways meet the current ones.
    fn add(&mut self, others: Vec<u32>) {
        /// With more, they first come to a point of their own. Without it, thousands of
        /// `#[cfg]` in a row would need millions of arrows.
        const MAX: usize = 8;

        self.current.extend(others);
        if self.current.len() > MAX {
            self.add_point(None);
        }
    }

    fn lead_to(&mut self, to: u32) {
        self.arrows
            .extend(self.current.iter().map(|&from| (from, to)));
    }

    /// Goes to a new point. If nothing leads there, it stays apart, and so does what comes next.
    fn add_point(&mut self, node: Option<NodeId>) -> u32 {
        let point = self.nodes.len() as u32;
        self.nodes.push(node);
        if !self.current.is_empty() {
            self.lead_to(point);
            self.current = vec![point];
        }
        point
    }

    /// Plans the parts of some code in the order they run.
    fn visit(&mut self, node: NodeId) {
        // With `#[cfg(unix)]`, it can be missing. An arm is not, see `choice`.
        let is_arm = matches!(self.tree.kind(node), Kind::Arm { .. });
        match self.tree.is_conditional(node) && !is_arm || self.is_optional(node) {
            true => self.plan(vec![Todo::Save, Todo::Always(node), Todo::Meet]),
            false => self.visit_always(node),
        }
    }

    fn is_optional(&self, node: NodeId) -> bool {
        let span = self.tree.node(node).span;
        let count = self
            .optional
            .partition_point(|part| part.start <= span.start);
        let last = self.optional[..count].last();
        last.is_some_and(|part| span.end <= part.end)
    }

    fn visit_always(&mut self, node: NodeId) {
        use Todo::{Asked, Back, Close, Done, Meet, Open, Save, Swap, Test, Visit};

        let tree = self.tree;
        let mut plan = Vec::new();
        match tree.kind(node) {
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                plan.extend([Test(*condition), Visit(*then), Swap]);
                plan.extend(otherwise.map(Visit));
                plan.push(Meet);
            }
            Kind::Let {
                pattern,
                value,
                otherwise,
                ..
            } => {
                plan.extend(value.map(Visit));
                if let Some(otherwise) = otherwise {
                    plan.extend([Save, Asked(node), Swap, Visit(*otherwise), Back]);
                }
                plan.push(Visit(*pattern));
            }
            Kind::Assign { target, value, .. } => plan.extend([Visit(*value), Visit(*target)]),
            Kind::Return { value: Some(value) } => {
                let values = self.last_values(*value);
                if values.len() > 1 {
                    self.returned.extend(values);
                }
                plan.push(Visit(*value));
            }
            Kind::Loop { body, .. } => plan.extend([Open(node), Visit(*body), Close]),
            Kind::While {
                condition, body, ..
            } => plan.extend([Open(node), Test(*condition), Visit(*body), Close, Meet]),
            Kind::For {
                pattern,
                over,
                body,
                ..
            } => plan.extend([
                Visit(*over),
                Open(node),
                Save,
                Visit(*pattern),
                Visit(*body),
                Close,
                Meet,
            ]),
            Kind::Match { on, arms } if !is_a_test(tree, node) => {
                plan.push(Visit(*on));
                plan.extend(self.choice(arms));
            }
            Kind::Macro { args, .. } => plan.extend(self.macro_call(node, args)),
            // Nothing runs at the name of a function. `x.f` in `(x.f)(y)` is not only a name.
            Kind::Call { callee, args } if matches!(tree.kind(*callee), Kind::Path { .. }) => {
                plan.extend(args.iter().copied().map(Visit));
            }
            Kind::Block { label, body, value } => {
                let all: Vec<NodeId> = body.iter().copied().chain(*value).collect();
                plan.extend(label.map(|_| Open(node)));
                plan.extend(self.one_after_another(&all));
                plan.extend(label.map(|_| Close));
            }
            kind if Self::is_one_piece(kind) => {}
            kind => match self.value(node) {
                Some(both) => plan.extend(both),
                None => plan.extend(parts_that_run(kind).into_iter().map(Visit)),
            },
        }
        plan.push(Done(node));
        self.plan(plan);
    }

    /// Plans a condition, see [`Todo::Test`].
    fn test(&mut self, node: NodeId) {
        use Todo::{Asked, Never, Save, Swap, Tested, Visit};

        let tree = self.tree;
        let mut plan = match tree.kind(node) {
            Kind::Literal(Literal::Bool) => {
                let is_false = tree.text(tree.node(node).span) == "false";
                let mut plan = vec![Visit(node), Never];
                plan.extend(is_false.then_some(Swap));
                return self.plan(plan);
            }
            _ => match self.answers(node) {
                Some(both) => both,
                // It can be both.
                None => return self.plan(vec![Visit(node), Save, Asked(node)]),
            },
        };
        plan.push(Tested(node));
        self.plan(plan);
    }

    /// Plans a condition that is only a value here, as in `let ok = a && b`.
    fn value(&self, node: NodeId) -> Option<Vec<Todo>> {
        let mut plan = self.answers(node)?;
        plan.extend([Todo::Valued(node), Todo::Meet]);
        Some(plan)
    }

    /// The same as `test` for code where the parts say more than all of it, such as `a && b`. If
    /// `b` was true, `a` was too.
    fn answers(&self, node: NodeId) -> Option<Vec<Todo>> {
        use Todo::{Asked, Join, Save, Swap, Test, Visit};

        let tree = self.tree;
        Some(match tree.kind(node) {
            Kind::Binary { left, right, op } => match tree.text(*op) {
                "&&" => vec![Test(*left), Test(*right), Join],
                "||" => vec![Test(*left), Swap, Test(*right), Swap, Join, Swap],
                _ => return None,
            },
            Kind::Unary { op, value } if tree.text(*op) == "!" => vec![Test(*value), Swap],
            Kind::LetCondition { pattern, value } => {
                vec![Visit(*value), Save, Visit(*pattern), Asked(node)]
            }
            Kind::Macro { args, .. } => match args[..] {
                [one] if is_a_test(tree, one) => vec![Test(one)],
                _ => return None,
            },
            // `matches!(on, pattern if guard)`
            Kind::Match { on, arms } if is_a_test(tree, node) => {
                let mut plan = vec![Visit(*on)];
                plan.extend(self.fit(arms[0], false));
                plan
            }
            _ => return None,
        })
    }

    /// Some lines of code. For `#[cfg(unix)] a(); #[cfg(not(unix))] b();`, one of them runs.
    fn one_after_another(&self, all: &[NodeId]) -> Vec<Todo> {
        let is_conditional = |&node: &NodeId| self.tree.is_conditional(node);
        let runs = all.chunk_by(|one, next| is_conditional(one) && is_conditional(next));
        let mut plan = Vec::new();
        for run in runs {
            match together(self.tree, run) {
                Some(mut after) => {
                    let last = after.pop().unwrap_or_default();
                    plan.push(Todo::Group);
                    let parts = run.iter().zip(after);
                    plan.extend(parts.map(|(&node, after)| Todo::Part(node, after)));
                    plan.push(Todo::Ungroup(last));
                }
                None => plan.extend(run.iter().copied().map(Todo::Visit)),
            }
        }
        plan
    }

    /// Only one of these runs. With a `#[cfg]`, an arm can be missing, but then it is another
    /// one.
    fn choice(&self, arms: &[NodeId]) -> Vec<Todo> {
        use Todo::{Done, Meet, Swap, Visit};

        let mut plan = Vec::new();
        for (number, &arm) in arms.iter().enumerate() {
            plan.extend(self.fit(arm, number + 1 == arms.len()));
            if let Kind::Arm { body, .. } = *self.tree.kind(arm) {
                plan.extend([Visit(body), Done(arm)]);
            }
            // The last saved place is where the next one starts. From now on, it holds where this
            // one ends.
            plan.push(Swap);
        }
        plan.extend(arms.iter().map(|_| Meet));
        plan
    }

    /// Plans the pattern and the guard of an arm. After that, the current ways are those where
    /// both fit, and the last saved place has those that go to the next arm.
    fn fit(&self, arm: NodeId, is_last: bool) -> Vec<Todo> {
        use Todo::{Asked, Join, Never, Save, Test, Visit};

        let Kind::Arm { pattern, guard, .. } = *self.tree.kind(arm) else {
            return vec![if is_last { Never } else { Save }, Visit(arm)];
        };
        let is_open = !fits_always(self.tree, pattern);
        // After `x if guard`, the next one is only tried if the guard says no. But one with a
        // `#[cfg]` can be missing.
        let is_there = !self.tree.is_conditional(arm);
        let is_sure = is_there && (is_last || !is_open && guard.is_some());
        let mut plan = vec![if is_sure { Never } else { Save }, Visit(pattern)];
        // Without this arm, nobody knows if its pattern would fit.
        if is_open && is_there {
            plan.push(Asked(pattern));
        }
        plan.extend(guard.iter().flat_map(|&guard| [Test(guard), Join]));
        plan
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

    /// Plans the inputs of a macro. `assert!(a && b)` only goes on if both are true.
    fn macro_call(&self, node: NodeId, args: &[NodeId]) -> Vec<Todo> {
        use Todo::{Asked, Back, Fail, Meet, Save, Swap, Test, Visit};

        let place = self.same_macro(Place { node, ..self.root });
        let file = self.project.file(place.file);
        let name = macro_name(self.project, file, file.tree.name_node(place.node));
        let name = name.unwrap_or_default();
        let inputs = || args.iter().copied().map(Visit);
        match name {
            "select" | "select_biased" => return self.select(node, args),
            // Without an answer yet, `ready!` ends the function, and the caller asks again later.
            "ready" => {
                let mut plan: Vec<Todo> = inputs().collect();
                plan.extend([Save, Fail(node, ExitKind::Return), Back]);
                return plan;
            }
            _ => {}
        }
        if let Some((kind, false)) = ends(self.project, place) {
            // The first ones are always read, and the others are for the message.
            let is_equal = name.ends_with("_eq") || name.ends_with("_ne");
            let (first, others) = args.split_at(args.len().min(1 + usize::from(is_equal)));
            let mut plan = Vec::new();
            match first {
                [one] if !is_equal => plan.push(Test(*one)),
                all => {
                    plan.extend(all.iter().copied().map(Visit));
                    plan.extend([Save, Asked(node)]);
                }
            }
            plan.push(Swap);
            plan.extend(others.iter().copied().map(Visit));
            plan.extend([Fail(node, kind), Back]);
            // Only a debug build has it.
            if name.starts_with("debug_") {
                plan.insert(0, Save);
                plan.push(Meet);
            }
            return plan;
        }
        self.value(node).unwrap_or_else(|| {
            let mut plan = self.one_after_another(args);
            // `debug!` only reads its inputs if somebody wants to see them, and `defer!` later.
            if !runs_its_inputs(name) {
                plan.insert(0, Save);
                plan.push(Meet);
            }
            plan
        })
    }

    /// It waits for all of them, again and again, until one is there. Only that one runs.
    fn select(&self, node: NodeId, branches: &[NodeId]) -> Vec<Todo> {
        use Todo::{Again, Back, Close, Done, Leave, Open, Save, Test, Visit};

        let mut plan = vec![Open(node)];
        for &branch in branches {
            plan.push(Save);
            match self.tree.kind(branch) {
                Kind::If {
                    condition, then, ..
                } => plan.extend([
                    Test(*condition),
                    Again,
                    Visit(*then),
                    Done(branch),
                    Leave,
                    // It has something else than it wants.
                    Back,
                    Again,
                ]),
                Kind::Match { on, arms } => {
                    plan.extend([Visit(*on), Again]);
                    plan.extend(self.choice(arms));
                    plan.extend([Done(branch), Leave]);
                }
                _ => plan.extend([Visit(branch), Leave]),
            }
            plan.push(Back);
        }
        plan.push(Close);
        plan
    }

    /// Everything in some code has run.
    fn done(&mut self, node: NodeId) {
        let point = self.add_point(Some(node));
        self.points.push((node, point));
        match *self.tree.kind(node) {
            Kind::Return { value } => {
                let values = value.map_or_else(Vec::new, |value| self.last_values(value));
                match values[..] {
                    [one] if self.is_error(one) => self.leave(point, node, ExitKind::Error, true),
                    [] | [_] => self.leave(point, node, ExitKind::Return, true),
                    // Each branch has an exit of its own.
                    _ => self.current.clear(),
                }
            }
            Kind::OrReturn { value } => {
                let is_sure = self.is_error(value);
                self.leave(point, node, ExitKind::Error, is_sure);
                let after = self.add_point(None);
                let answer = Answer {
                    only_no_error: true,
                    ..Answer::new(node, true)
                };
                self.answer(after, answer, true);
            }
            Kind::Break { label, .. } => {
                match self.frame(label) {
                    Some(frame) => frame.leaves.push(point),
                    None => self.has_break = true,
                }
                self.current.clear();
            }
            Kind::Continue { label } => {
                match self.frame(label).and_then(|frame| frame.again) {
                    Some(again) => self.lead_to(again),
                    None => self.has_continue = true,
                }
                self.current.clear();
            }
            _ => {
                let place = Place { node, ..self.root };
                match ends(self.project, self.same_macro(place)) {
                    Some((kind, true)) => self.leave(point, node, kind, true),
                    // `macro_call` planned what happens.
                    Some((_, false)) => {}
                    None => {
                        if let Some(leaving) = self.macros.at(self.project, place) {
                            self.leave_macro(point, node, &leaving);
                        }
                    }
                }
            }
        }
        let is_last = self.last.binary_search(&node).is_ok();
        if !self.current.is_empty() && (is_last || self.returned.contains(&node)) {
            let kind = match self.is_error(node) {
                true => ExitKind::Error,
                false if is_last => ExitKind::End,
                false => ExitKind::Return,
            };
            // It has a point of its own, so that the end also comes after the last value.
            let end = self.add_point(None);
            self.leave(end, node, kind, false);
        }
    }

    fn last_values(&self, node: NodeId) -> Vec<NodeId> {
        self.project.last_values(Place { node, ..self.root })
    }

    /// Whether this is `Err(x)`, of the standard library.
    fn is_error(&self, node: NodeId) -> bool {
        let Kind::Call { callee, .. } = *self.tree.kind(node) else {
            return false;
        };
        let name = self.tree.kind(callee).name();
        let names = self.project.file(self.root.file).names.globals(callee);
        name.is_some_and(|name| self.tree.text(name) == "Err")
            && names
                .iter()
                .all(|name| matches!(&**name, "Err" | "std::result::Result::Err"))
    }

    /// The function can end here, and always does with `is_sure`.
    fn leave(&mut self, point: u32, node: NodeId, kind: ExitKind, is_sure: bool) {
        self.exits.push((point, node, kind));
        if is_sure {
            self.current.clear();
        }
    }

    /// One of the project's own macros can leave the function, or the loop around it.
    fn leave_macro(&mut self, point: u32, node: NodeId, leaving: &Leaving) {
        for &kind in &leaving.exits {
            self.leave(point, node, kind, false);
        }
        if leaving.has_break
            && let Some(frame) = self.frame(None)
        {
            frame.leaves.push(point);
        }
        if leaving.has_continue
            && let Some(again) = self.frame(None).and_then(|frame| frame.again)
        {
            self.lead_to(again);
        }
        if !leaving.goes_on {
            self.current.clear();
        }
    }

    /// For one of the project's own macros that only passes everything on, the one that gets it.
    fn same_macro(&self, call: Place) -> Place {
        self.project.same_macro(call).unwrap_or(call)
    }

    /// What a `break` or `continue` leaves.
    fn frame(&mut self, label: Option<Span>) -> Option<&mut Frame> {
        let tree = self.tree;
        let mut frames = self.frames.iter_mut().rev();
        frames.find(|frame| {
            let (own, is_loop) = match *tree.kind(frame.node) {
                Kind::Loop { label, .. } | Kind::While { label, .. } | Kind::For { label, .. } => {
                    (label, true)
                }
                Kind::Block { label, .. } => (label, false),
                _ => (None, false),
            };
            match label {
                Some(label) => own.is_some_and(|own| tree.text(own) == tree.text(label)),
                None => is_loop,
            }
        })
    }
}

/// Whether a macro always runs what is in it, right where it is. For all others, nobody knows.
/// The ones that end a function are in [`ends`].
fn runs_its_inputs(name: &str) -> bool {
    matches!(
        name,
        "addr_of"
            | "addr_of_mut"
            | "anyhow"
            | "bail"
            | "btreemap"
            | "cfg_if"
            | "dbg"
            | "eprint"
            | "eprintln"
            | "eyre"
            | "format"
            | "format_args"
            | "formatdoc"
            | "hashmap"
            | "hashset"
            | "indexmap"
            | "join"
            | "json"
            | "matches"
            | "miette"
            | "panic"
            | "pin"
            | "pin_mut"
            | "print"
            | "println"
            | "query"
            | "query_as"
            | "query_scalar"
            | "smallvec"
            | "todo"
            | "try"
            | "try_join"
            | "unimplemented"
            | "unreachable"
            | "vec"
            | "write"
            | "writeln"
    )
}

/// What is in some code, without the types and the names of types. They have no point, so they
/// belong to what is around them.
fn parts_that_run(kind: &Kind) -> Vec<NodeId> {
    let mut parts = Vec::new();
    match kind {
        Kind::Path { .. } => {}
        Kind::Param { pattern: part, .. } | Kind::Cast { value: part, .. } => parts.push(*part),
        Kind::MethodCall { receiver, args, .. } => {
            parts.push(*receiver);
            parts.extend(args);
        }
        Kind::New { fields, base, .. } => parts.extend(fields.iter().chain(base)),
        Kind::Pattern { parts: inner, .. } => parts.extend(inner),
        kind => kind.each_child(&mut |child| parts.push(child)),
    }
    parts
}

/// Whether a pattern is only `x` or `_`.
fn fits_always(tree: &Tree, pattern: NodeId) -> bool {
    match tree.kind(pattern) {
        Kind::Binding { inner, .. } => inner.is_none(),
        // `[]` looks the same, but only fits an empty list.
        Kind::Pattern { path: None, parts } => {
            parts.is_empty() && !tree.text(tree.node(pattern).span).starts_with('[')
        }
        _ => false,
    }
}

/// Whether this is the `match` that stands for `matches!(x, Some(y) if y > 1)`.
fn is_a_test(tree: &Tree, node: NodeId) -> bool {
    let Kind::Match { arms, .. } = tree.kind(node) else {
        return false;
    };
    let around = tree.node(node).parent.map(|parent| tree.kind(parent));
    let Some(Kind::Macro { path, .. }) = around else {
        return false;
    };
    let name = tree.kind(*path).name();
    arms.len() == 1 && name.is_some_and(|name| tree.text(name).ends_with("matches"))
}
