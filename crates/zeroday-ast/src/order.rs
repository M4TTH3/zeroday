//! In which order the code of a function can run.

use crate::{ExitKind, Kind, NodeId, Place, Project, Span, Tree, ends, macro_name};

/// The ways through a function, a closure or an `async` block.
///
/// Each piece of code in it has a point, where it is done. In `save(check(x))`, that is first
/// `x`, then `check(x)` and then `save(..)`. The names `check` and `save` have none, because
/// nothing runs there. A closure, an `async` block or a function in there is one piece, because
/// it can run at any time or never.
#[derive(Debug)]
pub struct Order {
    /// What is done at each point. `None` for the start, for the end, and for places where ways
    /// meet.
    nodes: Vec<Option<NodeId>>,
    /// The point of each piece of code, sorted by code.
    points: Vec<(NodeId, u32)>,
    next: Arrows,
    before: Arrows,
    exits: Vec<(u32, NodeId, ExitKind)>,
}

/// Where the ways go from each point.
#[derive(Debug)]
struct Arrows {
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

/// What can run before some code.
#[derive(Debug, Default, PartialEq)]
pub struct Before {
    /// The code, sorted by number.
    pub nodes: Vec<NodeId>,
    /// Whether one of the ways comes from the start of the function.
    pub from_start: bool,
}

/// The point where the function starts.
const START: u32 = 0;

impl Order {
    /// Whether code runs on its own, and has an order of its own.
    pub fn is_root(kind: &Kind) -> bool {
        matches!(
            kind,
            Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. }
        )
    }

    /// The function, closure or `async` block that some code belongs to.
    pub fn root_of(tree: &Tree, node: NodeId) -> Option<NodeId> {
        let mut around = tree.around(node);
        around.find(|&id| Self::is_root(tree.kind(id)))
    }

    /// Reads a function, closure or `async` block.
    pub fn of(project: &Project, root: Place) -> Self {
        let mut builder = Builder {
            project,
            root,
            tree: &project.file(root.file).tree,
            nodes: vec![None],
            points: vec![(root.node, START)],
            arrows: Vec::new(),
            exits: Vec::new(),
            last: Vec::new(),
            current: vec![START],
            saved: Vec::new(),
            frames: Vec::new(),
            todo: Vec::new(),
        };
        builder.run();
        builder.finish()
    }

    /// How many points it has, as a measure for how much memory it takes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether there is nothing in it, as for a function without a body.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    /// All ways that start after some code, or at the start of the function if this is the
    /// function itself. A way ends where `stop` says so. That code is not a part of it. `None`
    /// if the code is not in this function.
    pub fn after(&self, tree: &Tree, from: NodeId, stop: &dyn Fn(NodeId) -> bool) -> Option<After> {
        let (seen, stops) = self.walk(self.point(tree, from)?, stop, &self.next);
        let exits = self
            .exits
            .iter()
            .filter(|(point, ..)| seen[*point as usize]);
        Some(After {
            exits: exits.map(|&(_, node, kind)| (node, kind)).collect(),
            nodes: self.found(&seen),
            stops,
        })
    }

    /// All ways that lead to some code. They go back until `stop` says so. `None` if nothing
    /// leads there, because it is the function itself or not in it.
    pub fn before(&self, tree: &Tree, to: NodeId, stop: &dyn Fn(NodeId) -> bool) -> Option<Before> {
        let to = self.point(tree, to).filter(|&to| to != START)?;
        let (seen, _) = self.walk(to, stop, &self.before);
        Some(Before {
            from_start: seen[START as usize],
            nodes: self.found(&seen),
        })
    }

    /// Whether the function can get past some code. Not if the code always ends with something
    /// like `return` or `break`, or if it never runs.
    pub fn is_passed(&self, tree: &Tree, node: NodeId) -> bool {
        let point = self.point(tree, node);
        point.is_some_and(|point| point == START || !self.before.from(point).is_empty())
    }

    /// Where some code is done.
    fn point(&self, tree: &Tree, node: NodeId) -> Option<u32> {
        self.piece(tree, node).map(|(_, point)| point)
    }

    /// The piece that some code belongs to. That is mostly the code itself. A type or a name does
    /// not run, so it belongs to what is around it.
    pub fn piece_of(&self, tree: &Tree, node: NodeId) -> Option<NodeId> {
        self.piece(tree, node).map(|(piece, _)| piece)
    }

    fn piece(&self, tree: &Tree, node: NodeId) -> Option<(NodeId, u32)> {
        let mut around = std::iter::once(node).chain(tree.around(node));
        around.find_map(|node| {
            let place = self.points.binary_search_by_key(&node, |&(node, _)| node);
            place.ok().map(|place| self.points[place])
        })
    }

    /// The points that arrows lead to, and the code where that stopped.
    fn walk(
        &self,
        from: u32,
        stop: &dyn Fn(NodeId) -> bool,
        arrows: &Arrows,
    ) -> (Vec<bool>, Vec<NodeId>) {
        let mut seen = vec![false; self.nodes.len()];
        let mut stops = Vec::new();
        let mut todo = vec![from];
        while let Some(at) = todo.pop() {
            for &to in arrows.from(at) {
                let place = to as usize;
                if seen[place] {
                    continue;
                }
                match self.nodes[place].filter(|&node| stop(node)) {
                    Some(node) => stops.push(node),
                    None => {
                        seen[place] = true;
                        todo.push(to);
                    }
                }
            }
        }
        stops.sort_unstable();
        stops.dedup();
        (seen, stops)
    }

    fn found(&self, seen: &[bool]) -> Vec<NodeId> {
        let nodes = self.nodes.iter().zip(seen);
        let mut nodes: Vec<NodeId> = nodes
            .filter_map(|(node, &seen)| node.filter(|_| seen))
            .collect();
        nodes.sort_unstable();
        nodes
    }
}

impl Arrows {
    /// Sorts arrows by where they start.
    fn new(points: usize, all: impl Iterator<Item = (u32, u32)> + Clone) -> Self {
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

    fn from(&self, point: u32) -> &[u32] {
        let point = point as usize;
        &self.to[self.starts[point] as usize..self.starts[point + 1] as usize]
    }
}

/// What to do next. Code can be nested very deeply, so this does not call itself.
enum Todo {
    Visit(NodeId),
    /// The code in it is read, so it is done now.
    Done(NodeId),
    /// Remembers where we are, to go on from there on another way.
    Save,
    /// Goes back to the last saved place, and saves this one instead.
    Swap,
    /// The ways from the last saved place meet the current ones.
    Meet,
    /// Goes on from the last saved place only.
    Back,
    /// The next way from the last saved place can also start here.
    Offer,
    /// The start of a loop, of a block with a label, or of a `select!`.
    Open(NodeId),
    /// One branch of a `select!` waited for its value. The others can still do that.
    Again,
    /// This branch of a `select!` is done.
    Leave,
    /// The end of it. Goes on after it.
    Close,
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
    root: Place,
    tree: &'a Tree,
    nodes: Vec<Option<NodeId>>,
    points: Vec<(NodeId, u32)>,
    arrows: Vec<(u32, u32)>,
    exits: Vec<(u32, NodeId, ExitKind)>,
    /// The code that gives the result, sorted.
    last: Vec<NodeId>,
    /// The points that lead to the next one. Empty after a `return`.
    current: Vec<u32>,
    saved: Vec<Vec<u32>>,
    frames: Vec<Frame>,
    todo: Vec<Todo>,
}

impl Builder<'_> {
    fn run(&mut self) {
        let (params, body) = match self.tree.kind(self.root.node) {
            Kind::Function { params, body, .. } => (&params[..], *body),
            Kind::Closure { params, body, .. } => (&params[..], Some(*body)),
            Kind::Async { body } => (&[][..], Some(*body)),
            _ => return,
        };
        self.last = body.map_or_else(Vec::new, |body| self.tree.last_values(body));
        self.last.sort_unstable();
        let all = params.iter().copied().chain(body);
        self.plan(all.map(Todo::Visit).collect());
        while let Some(todo) = self.todo.pop() {
            self.act(todo);
        }
    }

    fn finish(mut self) -> Order {
        self.points.sort_unstable();
        let count = self.nodes.len();
        let back = self.arrows.iter().map(|&(from, to)| (to, from));
        Order {
            next: Arrows::new(count, self.arrows.iter().copied()),
            before: Arrows::new(count, back),
            nodes: self.nodes,
            points: self.points,
            exits: self.exits,
        }
    }

    /// Does these things next, the first one first.
    fn plan(&mut self, all: Vec<Todo>) {
        self.todo.extend(all.into_iter().rev());
    }

    fn act(&mut self, todo: Todo) {
        match todo {
            Todo::Visit(node) => self.visit(node),
            Todo::Done(node) => self.done(node),
            Todo::Save => self.saved.push(self.current.clone()),
            Todo::Swap => self.swap(),
            Todo::Meet => {
                let saved = self.saved.pop().unwrap_or_default();
                self.add(saved);
            }
            Todo::Back => self.current = self.saved.pop().unwrap_or_default(),
            Todo::Offer => {
                let here = self.current.clone();
                self.swap();
                self.add(here);
                self.swap();
            }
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
        }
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
        use Todo::{Back, Close, Done, Meet, Open, Save, Swap, Visit};

        let tree = self.tree;
        let mut plan = Vec::new();
        // With `#[cfg(unix)]`, it can be missing.
        let is_conditional = tree.is_conditional(node);
        if is_conditional {
            plan.push(Save);
        }
        match tree.kind(node) {
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                plan.extend([Visit(*condition), Save, Visit(*then), Swap]);
                plan.extend(otherwise.map(Visit));
                plan.push(Meet);
            }
            Kind::Binary { left, right, op } if matches!(tree.text(*op), "&&" | "||") => {
                plan.extend([Visit(*left), Save, Visit(*right), Meet]);
            }
            Kind::Let {
                pattern,
                value,
                otherwise,
                ..
            } => {
                plan.extend(value.map(Visit));
                if let Some(otherwise) = otherwise {
                    plan.extend([Save, Visit(*otherwise), Back]);
                }
                plan.push(Visit(*pattern));
            }
            Kind::LetCondition { pattern, value } => plan.extend([Visit(*value), Visit(*pattern)]),
            Kind::Assign { target, value, .. } => plan.extend([Visit(*value), Visit(*target)]),
            Kind::Loop { body, .. } => plan.extend([Open(node), Visit(*body), Close]),
            Kind::While {
                condition, body, ..
            } => plan.extend([
                Open(node),
                Visit(*condition),
                Save,
                Visit(*body),
                Close,
                Meet,
            ]),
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
            Kind::Match { on, arms } => {
                plan.push(Visit(*on));
                plan.extend(self.choice(arms));
            }
            Kind::Macro { path, args } => match self.macro_name(*path) {
                Some("select" | "select_biased") => plan.extend(self.select(node, args)),
                _ => plan.extend(args.iter().copied().map(Visit)),
            },
            // Nothing runs at the name of a function. `x.f` in `(x.f)(y)` is not only a name.
            Kind::Call { callee, args } if matches!(tree.kind(*callee), Kind::Path { .. }) => {
                plan.extend(args.iter().copied().map(Visit));
            }
            Kind::Block {
                label: Some(_),
                body,
                value,
            } => {
                plan.push(Open(node));
                plan.extend(body.iter().copied().chain(*value).map(Visit));
                plan.push(Close);
            }
            kind if Self::is_one_piece(kind) => {}
            kind => kind.each_child(&mut |child| plan.push(Visit(child))),
        }
        plan.push(Done(node));
        if is_conditional {
            plan.push(Meet);
        }
        self.plan(plan);
    }

    /// Only one of these runs.
    fn choice(&self, arms: &[NodeId]) -> Vec<Todo> {
        let mut plan = Vec::new();
        let Some((&last, others)) = arms.split_last() else {
            return plan;
        };
        for &arm in others {
            // Where the next one starts.
            plan.push(Todo::Save);
            match self.tree.kind(arm) {
                Kind::Arm {
                    pattern,
                    guard: Some(guard),
                    body,
                } => plan.extend([
                    Todo::Visit(*pattern),
                    Todo::Visit(*guard),
                    // If the guard says no, the next one is tried.
                    Todo::Offer,
                    Todo::Visit(*body),
                    Todo::Done(arm),
                ]),
                _ => plan.push(Todo::Visit(arm)),
            }
            // From now on, that place holds where this one ends.
            plan.push(Todo::Swap);
        }
        plan.push(Todo::Visit(last));
        plan.extend(others.iter().map(|_| Todo::Meet));
        plan
    }

    /// Code that does not run here, or where it does not matter in which order.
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
            )
    }

    /// It waits for all of them, again and again, until one is there. Only that one runs.
    fn select(&self, node: NodeId, branches: &[NodeId]) -> Vec<Todo> {
        use Todo::{Again, Back, Close, Done, Leave, Open, Save, Visit};

        let mut plan = vec![Open(node)];
        for &branch in branches {
            plan.push(Save);
            match self.tree.kind(branch) {
                Kind::If {
                    condition, then, ..
                } => plan.extend([Visit(*condition), Again, Visit(*then), Done(branch)]),
                Kind::Match { on, arms } => {
                    plan.extend([Visit(*on), Again]);
                    plan.extend(self.choice(arms));
                    plan.push(Done(branch));
                }
                _ => plan.push(Visit(branch)),
            }
            plan.extend([Leave, Back]);
        }
        plan.push(Close);
        plan
    }

    fn macro_name(&self, path: NodeId) -> Option<&str> {
        macro_name(self.project, self.project.file(self.root.file), path)
    }

    /// Everything in some code has run.
    fn done(&mut self, node: NodeId) {
        let point = self.add_point(Some(node));
        self.points.push((node, point));
        match *self.tree.kind(node) {
            Kind::Return { value } => {
                let kind = match value.is_some_and(|value| self.is_error(value)) {
                    true => ExitKind::Error,
                    false => ExitKind::Return,
                };
                self.leave(point, node, kind, true);
            }
            Kind::OrReturn { value } => {
                let is_sure = self.is_error(value);
                self.leave(point, node, ExitKind::Error, is_sure);
            }
            Kind::Break { label, .. } => {
                if let Some(frame) = self.frame(label) {
                    frame.leaves.push(point);
                }
                self.current.clear();
            }
            Kind::Continue { label } => {
                if let Some(again) = self.frame(label).and_then(|frame| frame.again) {
                    self.lead_to(again);
                }
                self.current.clear();
            }
            _ => {
                let place = Place { node, ..self.root };
                if let Some((kind, is_sure)) = ends(self.project, place) {
                    self.leave(point, node, kind, is_sure);
                }
            }
        }
        if !self.current.is_empty() && self.last.binary_search(&node).is_ok() {
            let kind = match self.is_error(node) {
                true => ExitKind::Error,
                false => ExitKind::End,
            };
            // It has a point of its own, so that the end also comes after the last value.
            let end = self.add_point(None);
            self.leave(end, node, kind, false);
        }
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
