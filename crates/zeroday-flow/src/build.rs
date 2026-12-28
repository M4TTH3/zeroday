//! Cuts a function into simple steps.

use std::collections::HashMap;

use zeroday_ast::{File, Kind, Literal, NodeId, Span, Tree, VariableId};

use crate::graph::{Action, Arrow, Block, Call, Graph, Step, StepId, Test, Value, Var, Variable};

/// How many steps a function can have. The longest ones in real code have about
/// 20,000, and are written by programs.
const MAX_STEPS: usize = 100_000;

/// How often the code of a closure is put where the closure is called.
const MAX_COPIES: usize = 10;

impl Graph {
    /// Makes the graph of a function. Gives `None` if it is far too long.
    pub fn of(file: &File, function: NodeId) -> Option<Graph> {
        let mut builder = Builder {
            file,
            tree: &file.tree,
            steps: Vec::new(),
            vars: Vec::new(),
            notes: Vec::new(),
            known: HashMap::new(),
            blocks: vec![Block::default(), Block::default()],
            current: 0,
            exits: Vec::new(),
            closures: HashMap::new(),
        };
        let result = builder.new_value(function);
        if let Kind::Function { params, body, .. } = file.tree.kind(function) {
            for (number, &param) in params.iter().enumerate() {
                builder.input(param, number);
            }
            builder.exits.push(Exit {
                label: None,
                is_function: true,
                leave: END,
                again: None,
                result,
            });
            if let Some(body) = body {
                let value = builder.value(*body);
                builder.set(function, result, vec![value]);
            }
            builder.go(END, None);
        }
        (builder.steps.len() <= MAX_STEPS).then(|| builder.finish(result))
    }
}

/// The number of the block where the function ends, until they are sorted.
const END: usize = 1;

/// What only the builder needs to know about a variable.
#[derive(Clone, Default)]
struct Note {
    /// Whether it is declared with `mut`.
    is_mutable: bool,
    /// Whether it is an input like `list: &mut Vec<u8>`.
    is_reference: bool,
    /// What it points to, as in `let r = &mut name`.
    target: Option<Var>,
}

/// Something that `break`, `continue`, `return` or `?` can leave.
struct Exit<'a> {
    label: Option<&'a str>,
    /// Whether it is a function, closure or `async` block, and not a loop.
    is_function: bool,
    /// The block after it.
    leave: usize,
    /// Where `continue` goes. `None` if it is not a loop.
    again: Option<usize>,
    result: Var,
}

/// A closure that was given a name, as in `let f = |x| x + 1`.
#[derive(Clone, Copy)]
struct Closure {
    node: NodeId,
    copies: usize,
    /// Whether we are in it right now.
    is_open: bool,
}

struct Builder<'a> {
    file: &'a File,
    tree: &'a Tree,
    steps: Vec<Step>,
    vars: Vec<Variable>,
    notes: Vec<Note>,
    /// The variables with a name.
    known: HashMap<VariableId, Var>,
    blocks: Vec<Block>,
    current: usize,
    exits: Vec<Exit<'a>>,
    closures: HashMap<Var, Closure>,
}

const FIXED: Value = Value::Fixed(None);

impl<'a> Builder<'a> {
    // Blocks and steps

    fn text(&self, span: Span) -> &'a str {
        self.tree.text(span)
    }

    fn new_block(&mut self) -> usize {
        self.blocks.push(Block::default());
        self.blocks.len() - 1
    }

    /// Adds an arrow from the current block.
    fn go(&mut self, to: usize, test: Option<Test>) {
        self.blocks[self.current].next.push(Arrow { to, test });
    }

    /// Goes to a new block, which only starts here.
    fn split(&mut self, test: Option<Test>) {
        let next = self.new_block();
        self.go(next, test);
        self.current = next;
    }

    /// Leaves for good. What comes after this is never reached from here.
    fn leave(&mut self, to: Option<usize>) {
        if let Some(to) = to {
            self.go(to, None);
        }
        self.current = self.new_block();
    }

    fn step(&mut self, node: NodeId, action: Action) -> StepId {
        let id = StepId(self.steps.len() as u32);
        // One more than allowed is enough to notice.
        if self.steps.len() <= MAX_STEPS {
            self.steps.push(Step { node, action });
            self.blocks[self.current].steps.push(id);
        }
        id
    }

    fn set(&mut self, node: NodeId, var: Var, from: Vec<Value>) {
        self.step(node, Action::Set(var, from));
    }

    // Variables

    fn new_var(&mut self, node: NodeId, is_named: bool) -> Var {
        self.vars.push(Variable {
            node,
            is_named,
            call: None,
        });
        self.notes.push(Note::default());
        Var(self.vars.len() as u32 - 1)
    }

    /// A value that has no name.
    fn new_value(&mut self, node: NodeId) -> Var {
        self.new_var(node, false)
    }

    fn note(&mut self, var: Var) -> &mut Note {
        &mut self.notes[var.0 as usize]
    }

    fn named(&mut self, id: VariableId) -> Var {
        if let Some(&var) = self.known.get(&id) {
            return var;
        }
        let node = self.file.names.created_at(id);
        let var = self.new_var(node, true);
        self.known.insert(id, var);
        if let Kind::Binding { mutable, .. } = self.tree.kind(node) {
            self.note(var).is_mutable = *mutable;
        }
        var
    }

    /// Makes a value from others.
    fn made_of(&mut self, node: NodeId, parts: Vec<Value>) -> Value {
        if parts.iter().all(|part| matches!(part, Value::Fixed(_))) {
            return FIXED;
        }
        let var = self.new_value(node);
        self.set(node, var, parts);
        Value::In(var, node)
    }

    /// The variables that change if somebody writes to a value.
    fn behind(&mut self, value: Value, is_borrowed: bool) -> Vec<Var> {
        const MAX_TARGETS: usize = 5;

        let Value::In(var, _) = value else {
            return Vec::new();
        };
        let note = self.note(var).clone();
        let is_direct = is_borrowed || note.is_mutable || note.is_reference;
        let mut found: Vec<Var> = is_direct.then_some(var).into_iter().collect();
        let mut target = note.target;
        while let Some(var) = target.filter(|var| !found.contains(var))
            && found.len() < MAX_TARGETS
        {
            found.push(var);
            target = self.note(var).target;
        }
        found
    }

    // Inputs and patterns

    fn input(&mut self, param: NodeId, number: usize) {
        let Kind::Param {
            pattern, mutable, ..
        } = *self.tree.kind(param)
        else {
            return;
        };
        let var = match self.tree.kind(pattern) {
            Kind::Binding { inner: None, .. } => self.variable(pattern),
            _ => None,
        };
        let input = var.unwrap_or_else(|| self.new_value(param));
        self.note(input).is_reference = mutable;
        self.step(param, Action::Input(input, number));
        if var.is_none() {
            self.bind(param, pattern, Value::In(input, param), None);
        }
    }

    fn variable(&mut self, node: NodeId) -> Option<Var> {
        let id = self.file.names.variable(node)?;
        Some(self.named(id))
    }

    /// Puts a value into the variables of a pattern. `step` is the code that
    /// does it, and `target` is what the value points to.
    fn bind(&mut self, step: NodeId, pattern: NodeId, value: Value, target: Option<Var>) {
        match self.tree.kind(pattern) {
            Kind::Binding { inner, mutable, .. } => {
                if let Some(var) = self.variable(pattern) {
                    self.set(step, var, vec![value]);
                    // A `mut` variable is changed itself, unless it is `&mut x`.
                    let own = match value {
                        Value::In(from, _) if !mutable => self.note(from).target,
                        _ => None,
                    };
                    self.note(var).target = target.or(own).filter(|&to| to != var);
                }
                if let Some(inner) = inner {
                    self.bind(step, *inner, value, target);
                }
            }
            Kind::Pattern { parts, .. } | Kind::AnyOf { options: parts } => {
                for &part in parts {
                    self.bind(step, part, value, target);
                }
            }
            Kind::Named { value: part, .. } => self.bind(step, *part, value, target),
            _ => {}
        }
    }

    /// Like [`Builder::bind`], for the code of a value. Takes `(a, b) = (c, d)`
    /// apart.
    fn bind_code(&mut self, step: NodeId, pattern: NodeId, code: NodeId) {
        let mut pairs = Vec::new();
        self.pair_up(pattern, code, &mut pairs);
        let values: Vec<_> = pairs
            .into_iter()
            .map(|(pattern, code)| (pattern, code, self.value(code)))
            .collect();
        for (pattern, code, value) in values {
            let target = self.target(code, value);
            self.bind(step, pattern, value, target);
            if let (Kind::Closure { .. }, Some(var)) =
                (self.tree.kind(code), self.variable(pattern))
            {
                let closure = Closure {
                    node: code,
                    copies: 0,
                    is_open: false,
                };
                self.closures.insert(var, closure);
            }
        }
    }

    fn pair_up(&self, pattern: NodeId, code: NodeId, pairs: &mut Vec<(NodeId, NodeId)>) {
        if let (Kind::Pattern { path: None, parts }, Kind::List { items }) =
            (self.tree.kind(pattern), self.tree.kind(code))
        {
            let is_rest = |&part: &NodeId| self.text(self.tree.node(part).span) == "..";
            if parts.len() == items.len() && !parts.iter().any(is_rest) {
                for (&part, &item) in parts.iter().zip(items) {
                    self.pair_up(part, item, pairs);
                }
                return;
            }
        }
        pairs.push((pattern, code));
    }

    /// What `&mut x` points to.
    fn target(&mut self, code: NodeId, value: Value) -> Option<Var> {
        match (self.tree.kind(code), value) {
            (Kind::Borrow { mutable: true, .. }, Value::In(var, _)) => Some(var),
            _ => None,
        }
    }

    // Values

    fn values(&mut self, nodes: &[NodeId]) -> Vec<Value> {
        nodes.iter().map(|&node| self.value(node)).collect()
    }

    /// Adds the steps that work out a value.
    fn value(&mut self, node: NodeId) -> Value {
        match self.tree.kind(node) {
            Kind::Path { .. } => match self.variable(node) {
                Some(var) => Value::In(var, node),
                None => FIXED,
            },
            Kind::Literal(Literal::Bool) => {
                Value::Fixed(Some(self.text(self.tree.node(node).span) == "true"))
            }
            Kind::Literal(_) => FIXED,

            // The same value in another form.
            Kind::Field { of: value, .. }
            | Kind::Await { value }
            | Kind::Borrow { value, .. }
            | Kind::Cast { value, .. } => self.same(node, *value),
            Kind::Named { value, .. } => self.value(*value),
            Kind::Index { of, index } => {
                let value = self.same(node, *of);
                self.value(*index);
                value
            }
            Kind::Unary { op, value } => match (self.text(*op), self.same(node, *value)) {
                ("!", Value::Fixed(known)) => Value::Fixed(known.map(|known| !known)),
                (_, value) => value,
            },

            // A new value made of others.
            Kind::Binary { op, left, right } => self.binary(node, self.text(*op), *left, *right),
            Kind::List { items } => {
                let parts = self.values(items);
                self.made_of(node, parts)
            }
            Kind::New { fields, base, .. } => {
                let mut parts = self.values(fields);
                parts.extend(base.map(|base| self.value(base)));
                self.made_of(node, parts)
            }
            Kind::Call { callee, args } => self.call(node, *callee, args),
            Kind::MethodCall { receiver, args, .. } => self.method_call(node, *receiver, args),
            Kind::Macro { path, args } => self.macro_call(node, *path, args),
            Kind::Closure { body, .. } => {
                // Nobody calls it here, so nothing is known about its inputs.
                let result = self.closure(node, &[]);
                self.made_of(*body, vec![result])
            }
            Kind::Async { body } => {
                let result = self.new_value(node);
                let after = self.new_block();
                self.function_body(*body, result, after);
                self.current = after;
                Value::In(result, node)
            }

            // Where it goes next.
            Kind::Block { label, body, value } => self.block(node, *label, body, *value),
            Kind::If {
                condition,
                then,
                otherwise,
            } => self.if_else(node, *condition, *then, *otherwise),
            Kind::LetCondition { .. } => {
                let after = self.new_block();
                self.condition(node, after);
                self.go(after, None);
                self.current = after;
                FIXED
            }
            Kind::Match { on, arms } => self.match_arms(node, *on, arms),
            Kind::Loop { label, body } => self.repeat(node, *label, *body, None),
            Kind::While {
                label,
                condition,
                body,
            } => self.repeat(node, *label, *body, Some(Head::While(*condition))),
            Kind::For {
                label,
                pattern,
                over,
                body,
            } => {
                let value = self.value(*over);
                let target = self.target(*over, value).or_else(|| match value {
                    Value::In(var, _) => self.note(var).target,
                    Value::Fixed(_) => None,
                });
                let head = Head::For(*pattern, value, target);
                self.repeat(node, *label, *body, Some(head))
            }
            Kind::OrReturn { value } => {
                let value = self.value(*value);
                let exit = self.exits.iter().rfind(|exit| exit.is_function);
                let leave = exit.map_or(END, |exit| exit.leave);
                // An error is not data, so it does not count as a result.
                self.go(leave, Some(Test { value, yes: false }));
                self.split(Some(Test { value, yes: true }));
                match value {
                    Value::In(var, _) => Value::In(var, node),
                    fixed => fixed,
                }
            }
            Kind::Return { value } => {
                self.jump(node, None, *value, |exit| exit.is_function);
                FIXED
            }
            Kind::Break { label, value } => {
                self.jump(node, *label, *value, |exit| exit.again.is_some());
                FIXED
            }
            Kind::Continue { label } => {
                let label = label.map(|label| self.text(label));
                let mut loops = self.exits.iter().rev().filter(|exit| exit.again.is_some());
                let exit = loops.find(|exit| label.is_none() || exit.label == label);
                let again = exit.and_then(|exit| exit.again);
                self.leave(again);
                FIXED
            }

            Kind::Let {
                pattern,
                value,
                otherwise,
                ..
            } => {
                self.create(node, *pattern, *value, *otherwise);
                FIXED
            }
            Kind::Assign { target, op, value } => {
                let from = self.value(*value);
                self.assign(node, *target, from, op.is_some());
                FIXED
            }
            Kind::Other { children, .. } => {
                let parts = self.values(children);
                match parts[..] {
                    [value] => value,
                    _ => self.made_of(node, parts),
                }
            }
            // Something defined in a function is not run there.
            _ => FIXED,
        }
    }

    /// A value that comes from another without a step, such as `a.b` from `a`.
    fn same(&mut self, node: NodeId, from: NodeId) -> Value {
        match self.value(from) {
            Value::In(var, _) => Value::In(var, node),
            fixed => fixed,
        }
    }

    fn binary(&mut self, node: NodeId, op: &str, left: NodeId, right: NodeId) -> Value {
        if matches!(op, "&&" | "||") {
            // The right side may not run.
            let after = self.new_block();
            self.condition(node, after);
            self.go(after, None);
            self.current = after;
            return FIXED;
        }
        let parts = vec![self.value(left), self.value(right)];
        match op {
            "==" | "!=" | "<" | ">" | "<=" | ">=" => FIXED,
            _ => self.made_of(node, parts),
        }
    }

    // Calls

    fn call(&mut self, node: NodeId, callee: NodeId, args: &[NodeId]) -> Value {
        let function = self.value(callee);
        if let Value::In(var, _) = function
            && let Some(closure) = self.closures.get_mut(&var)
            && closure.copies < MAX_COPIES
            && !closure.is_open
        {
            closure.copies += 1;
            closure.is_open = true;
            let code = closure.node;
            let inputs: Vec<Vec<Value>> = args.iter().map(|&arg| vec![self.value(arg)]).collect();
            let result = self.closure(code, &inputs);
            if let Some(closure) = self.closures.get_mut(&var) {
                closure.is_open = false;
            }
            return result;
        }
        let values = args.iter().map(|&arg| (arg, None)).collect();
        match function {
            // What a closure or a field holds can end up in the result.
            Value::In(..) => self.run(node, values, Some(function), false),
            Value::Fixed(_) => self.run(node, values, None, false),
        }
    }

    fn method_call(&mut self, node: NodeId, receiver: NodeId, args: &[NodeId]) -> Value {
        let value = self.value(receiver);
        let mut all = vec![(receiver, Some(value))];
        all.extend(args.iter().map(|&arg| (arg, None)));
        self.run(node, all, None, true)
    }

    /// Runs a function. An argument that was already worked out comes with its
    /// value.
    fn run(
        &mut self,
        node: NodeId,
        args: Vec<(NodeId, Option<Value>)>,
        extra: Option<Value>,
        is_method: bool,
    ) -> Value {
        let is_closure =
            |builder: &Self, arg: NodeId| matches!(builder.tree.kind(arg), Kind::Closure { .. });
        // A closure can get any of the others as its input, so it comes last.
        let mut values: Vec<Value> = Vec::new();
        for &(arg, known) in &args {
            values.push(match known {
                Some(value) => value,
                None if is_closure(self, arg) => FIXED,
                None => self.value(arg),
            });
        }
        let mut closures = Vec::new();
        let given: Vec<Value> = values.iter().copied().chain(extra).collect();
        for (number, &(arg, _)) in args.iter().enumerate() {
            if let Kind::Closure { params, .. } = self.tree.kind(arg) {
                let inputs = vec![given.clone(); params.len()];
                values[number] = self.closure(arg, &inputs);
                closures.push(number);
            }
        }

        let mut changes = Vec::new();
        for (number, &(arg, _)) in args.iter().enumerate() {
            let is_receiver = is_method && number == 0;
            let is_borrowed = matches!(self.tree.kind(arg), Kind::Borrow { mutable: true, .. });
            let can_change = is_receiver || is_borrowed || self.is_reference(values[number]);
            if can_change {
                let behind = self.behind(values[number], is_borrowed);
                changes.extend(behind.into_iter().map(|var| (number, var)));
            }
        }
        // `list.get_mut(0)` can give something that is still a part of `list`.
        let owner = changes.iter().find(|(number, _)| is_method && *number == 0);
        let owner = owner.map(|&(_, var)| var);
        values.extend(extra);
        self.finish_call(node, values, closures, changes, owner)
    }

    fn finish_call(
        &mut self,
        node: NodeId,
        args: Vec<Value>,
        closures: Vec<usize>,
        changes: Vec<(usize, Var)>,
        owner: Option<Var>,
    ) -> Value {
        let to = self.new_value(node);
        self.note(to).target = owner;
        let call = Action::Call(Call {
            to,
            args,
            closures,
            changes,
        });
        let step = self.step(node, call);
        self.vars[to.0 as usize].call = Some(step);
        Value::In(to, node)
    }

    /// Whether a value is a reference that can be used to change something.
    fn is_reference(&mut self, value: Value) -> bool {
        match value {
            Value::In(var, _) => {
                let note = self.note(var);
                note.is_reference || note.target.is_some() && !note.is_mutable
            }
            Value::Fixed(_) => false,
        }
    }

    /// Puts the code of a closure here. It can run any number of times.
    /// `inputs` has what each of its inputs can be.
    fn closure(&mut self, node: NodeId, inputs: &[Vec<Value>]) -> Value {
        let Kind::Closure { params, body, .. } = self.tree.kind(node) else {
            return FIXED;
        };
        let result = self.new_value(node);
        self.set(node, result, Vec::new());
        let head = self.new_block();
        let after = self.new_block();
        self.go(head, None);
        self.go(after, None);
        self.current = head;
        for (number, &param) in params.iter().enumerate() {
            let Kind::Param { pattern, .. } = *self.tree.kind(param) else {
                continue;
            };
            let from = inputs.get(number).cloned().unwrap_or_default();
            let value = match from[..] {
                [value] => value,
                _ => self.made_of(param, from),
            };
            let target = match value {
                Value::In(var, _) => self.note(var).target,
                Value::Fixed(_) => None,
            };
            self.bind(param, pattern, value, target);
        }
        let done = self.new_block();
        self.function_body(*body, result, done);
        self.current = done;
        self.go(head, None);
        self.go(after, None);
        self.current = after;
        Value::In(result, node)
    }

    /// The body of a closure or `async` block, which ends at `after`.
    fn function_body(&mut self, body: NodeId, result: Var, after: usize) {
        self.exits.push(Exit {
            label: None,
            is_function: true,
            leave: after,
            again: None,
            result,
        });
        let value = self.value(body);
        self.exits.pop();
        self.step(body, Action::Add(result, value));
        self.go(after, None);
    }

    fn macro_call(&mut self, node: NodeId, path: NodeId, args: &[NodeId]) -> Value {
        let name = self.tree.kind(path).name().map(|name| self.text(name));
        match (name, args) {
            (Some("assert" | "debug_assert"), [test, rest @ ..]) => {
                self.check(*test, rest, None);
                return FIXED;
            }
            // From `anyhow` and `eyre`. It returns an error if the test fails.
            (Some("ensure"), [test, rest @ ..]) => {
                let exit = self.exits.iter().rfind(|exit| exit.is_function);
                let leave = exit.map(|exit| exit.leave);
                self.check(*test, rest, leave);
                return FIXED;
            }
            _ => {}
        }
        let values: Vec<_> = args.iter().map(|&arg| (arg, None)).collect();
        let is_write = matches!(name, Some("write" | "writeln"));
        let value = self.run(node, values, None, is_write);
        match name {
            Some("panic" | "unreachable" | "todo" | "unimplemented") => self.leave(None),
            Some("bail") => {
                let exit = self.exits.iter().rfind(|exit| exit.is_function);
                let leave = exit.map(|exit| exit.leave);
                self.leave(leave);
            }
            _ => {}
        }
        value
    }

    /// Goes on if a test is true, and to `otherwise` if not.
    fn check(&mut self, test: NodeId, rest: &[NodeId], otherwise: Option<usize>) {
        let no = self.new_block();
        self.condition(test, no);
        let yes = self.current;
        self.current = no;
        self.values(rest);
        self.leave(otherwise);
        self.current = yes;
    }

    // Where it goes next

    fn block(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        body: &[NodeId],
        value: Option<NodeId>,
    ) -> Value {
        let Some(label) = label else {
            for &line in body {
                self.value(line);
            }
            return value.map_or(FIXED, |value| self.value(value));
        };
        let result = self.new_value(node);
        let after = self.new_block();
        self.exits.push(Exit {
            label: Some(self.text(label)),
            is_function: false,
            leave: after,
            again: None,
            result,
        });
        for &line in body {
            self.value(line);
        }
        if let Some(value) = value {
            let value = self.value(value);
            self.set(node, result, vec![value]);
        }
        self.exits.pop();
        self.go(after, None);
        self.current = after;
        Value::In(result, node)
    }

    /// Goes to a new block if a condition is true, and to `no` if not.
    fn condition(&mut self, node: NodeId, no: usize) {
        match self.tree.kind(node) {
            Kind::Binary { op, left, right } if self.text(*op) == "&&" => {
                self.condition(*left, no);
                self.condition(*right, no);
            }
            Kind::Binary { op, left, right } if self.text(*op) == "||" => {
                let (second, yes) = (self.new_block(), self.new_block());
                self.condition(*left, second);
                self.go(yes, None);
                self.current = second;
                self.condition(*right, no);
                self.go(yes, None);
                self.current = yes;
            }
            Kind::Unary { op, value } if self.text(*op) == "!" => {
                let yes = self.new_block();
                self.condition(*value, yes);
                self.go(no, None);
                self.current = yes;
            }
            Kind::LetCondition { pattern, value } => {
                let (pattern, code) = (*pattern, *value);
                let value = self.value(code);
                let yes = self.is_yes(pattern);
                let test = |yes: Option<bool>| yes.map(|yes| Test { value, yes });
                self.go(no, test(yes.map(|yes| !yes)));
                self.split(test(yes));
                let target = self.target(code, value);
                self.bind(node, pattern, value, target);
            }
            _ => {
                let value = self.value(node);
                self.go(no, Some(Test { value, yes: false }));
                self.split(Some(Test { value, yes: true }));
            }
        }
    }

    /// Whether a pattern is for `true`, `Ok` or `Some`, or for the other one.
    fn is_yes(&self, pattern: NodeId) -> Option<bool> {
        let path = match self.tree.kind(pattern) {
            Kind::Pattern { path, .. } => (*path)?,
            Kind::Literal(Literal::Bool) => {
                return Some(self.text(self.tree.node(pattern).span) == "true");
            }
            _ => pattern,
        };
        match self.file.names.globals(path) {
            [name] if name == "Ok" || name == "Some" => Some(true),
            [name] if name == "Err" || name == "None" => Some(false),
            _ => None,
        }
    }

    fn if_else(
        &mut self,
        node: NodeId,
        condition: NodeId,
        then: NodeId,
        otherwise: Option<NodeId>,
    ) -> Value {
        let result = self.new_value(node);
        let (no, after) = (self.new_block(), self.new_block());
        self.condition(condition, no);
        let value = self.value(then);
        self.set(then, result, vec![value]);
        self.go(after, None);
        self.current = no;
        if let Some(otherwise) = otherwise {
            let value = self.value(otherwise);
            self.set(otherwise, result, vec![value]);
        }
        self.go(after, None);
        self.current = after;
        Value::In(result, node)
    }

    fn match_arms(&mut self, node: NodeId, on: NodeId, arms: &[NodeId]) -> Value {
        let value = self.value(on);
        let target = self.target(on, value);
        let result = self.new_value(node);
        let after = self.new_block();
        let from = self.current;
        let starts: Vec<usize> = arms.iter().map(|_| self.new_block()).collect();
        for (number, &arm) in arms.iter().enumerate() {
            let Kind::Arm {
                pattern,
                guard,
                body,
            } = *self.tree.kind(arm)
            else {
                continue;
            };
            let test = self.is_yes(pattern).map(|yes| Test { value, yes });
            self.current = from;
            self.go(starts[number], test);
            self.current = starts[number];
            self.bind(pattern, pattern, value, target);
            if let Some(guard) = guard {
                let next = starts.get(number + 1).copied();
                let no = next.unwrap_or_else(|| self.new_block());
                self.condition(guard, no);
            }
            let value = self.value(body);
            self.set(body, result, vec![value]);
            self.go(after, None);
        }
        self.current = after;
        Value::In(result, node)
    }

    fn repeat(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        body: NodeId,
        head: Option<Head>,
    ) -> Value {
        let result = self.new_value(node);
        let (start, after) = (self.new_block(), self.new_block());
        self.go(start, None);
        self.current = start;
        match head {
            Some(Head::While(condition)) => self.condition(condition, after),
            Some(Head::For(pattern, value, target)) => {
                self.go(after, None);
                self.split(None);
                self.bind(node, pattern, value, target);
            }
            None => {}
        }
        self.exits.push(Exit {
            label: label.map(|label| self.text(label)),
            is_function: false,
            leave: after,
            again: Some(start),
            result,
        });
        self.value(body);
        self.exits.pop();
        self.go(start, None);
        self.current = after;
        Value::In(result, node)
    }

    /// `return` and `break`. Without a label, it leaves the closest one that
    /// `fits`.
    fn jump(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        value: Option<NodeId>,
        fits: impl Fn(&Exit) -> bool,
    ) {
        let value = value.map(|value| self.value(value));
        let label = label.map(|label| self.text(label));
        let mut exits = self.exits.iter().rev();
        let exit = exits.find(|exit| match label {
            Some(_) => exit.label == label,
            None => fits(exit),
        });
        let Some(&Exit { leave, result, .. }) = exit else {
            return self.leave(None);
        };
        if let Some(value) = value {
            self.step(node, Action::Add(result, value));
        }
        self.leave(Some(leave));
    }

    fn create(
        &mut self,
        node: NodeId,
        pattern: NodeId,
        value: Option<NodeId>,
        otherwise: Option<NodeId>,
    ) {
        let Some(code) = value else {
            return;
        };
        let Some(otherwise) = otherwise else {
            return self.bind_code(node, pattern, code);
        };
        let value = self.value(code);
        let yes = self.is_yes(pattern);
        let test = |yes: Option<bool>| yes.map(|yes| Test { value, yes });
        let from = self.current;
        self.split(test(yes.map(|yes| !yes)));
        self.value(otherwise);
        self.leave(None);
        self.current = from;
        self.split(test(yes));
        let target = self.target(code, value);
        self.bind(node, pattern, value, target);
    }

    fn assign(&mut self, node: NodeId, target: NodeId, from: Value, is_added: bool) {
        match self.tree.kind(target) {
            Kind::List { items } => {
                for &item in items {
                    self.assign(node, item, from, is_added);
                }
            }
            Kind::Path { .. } if !is_added => {
                if let Some(var) = self.variable(target) {
                    self.set(node, var, vec![from]);
                }
            }
            _ => {
                let place = self.value(target);
                for var in self.behind(place, true) {
                    self.step(node, Action::Add(var, from));
                }
            }
        }
    }

    // The end

    /// Leaves out blocks that never run, and numbers the others so that a block
    /// comes before those it leads to, except in a loop.
    fn finish(self, result: Var) -> Graph {
        let mut order = Vec::new();
        let mut seen = vec![false; self.blocks.len()];
        seen[0] = true;
        let mut work = vec![(0, 0)];
        while let Some((block, arrow)) = work.pop() {
            match self.blocks[block].next.get(arrow) {
                Some(next) => {
                    work.push((block, arrow + 1));
                    if !std::mem::replace(&mut seen[next.to], true) {
                        work.push((next.to, 0));
                    }
                }
                None => order.push(block),
            }
        }
        order.reverse();
        let mut numbers = vec![0; self.blocks.len()];
        for (new, &old) in order.iter().enumerate() {
            numbers[old] = new;
        }
        let mut blocks = self.blocks;
        let sorted = order.into_iter().map(|old| {
            let mut block = std::mem::take(&mut blocks[old]);
            for arrow in &mut block.next {
                arrow.to = numbers[arrow.to];
            }
            block
        });
        Graph {
            blocks: sorted.collect(),
            result,
            end: seen[END].then_some(numbers[END]),
            steps: self.steps,
            vars: self.vars,
        }
    }
}

/// What decides whether a loop goes on.
enum Head {
    While(NodeId),
    /// The pattern, the list, and what the items point to.
    For(NodeId, Value, Option<Var>),
}
