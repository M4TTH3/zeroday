//! What a pattern, a variable, a list and a closure take of a value.

use zeroday_ast::{Listed, listed};

use super::value::{Around, Inside, Value};
use super::{End, MAX_STEPS, Next, Run, Spot};
use crate::{Code, Kind};

/// How many assignments of one variable we look at.
const MAX_ASSIGNS: usize = 50;

/// How many uses of a list or a field we look at. Many checks can put something into the same one, and
/// each of them looks at all of the uses.
const MAX_USES: usize = 100;

impl<'a> Value<'a> {
    /// What a pattern does with it. `by` is the `let`, the condition, the loop or the `match`.
    pub fn taken_by(&self, pattern: Code<'a>, by: Code<'a>) -> Vec<Next<'a>> {
        let mut found = Vec::new();
        let mut todo = vec![(pattern, self.around.len())];
        while let Some((pattern, count)) = todo.pop() {
            let last = count.checked_sub(1).map(|last| self.around[last]);
            let is_in_other = matches!(last, Some(Around::Other | Around::Next));
            let was_in_other = self.around[count..].contains(&Around::Other);
            // For `_ if x`, the guard is in the text too.
            let is_any = pattern.text().split_whitespace().next() == Some("_");
            match (pattern.kind(), pattern.is_for_good()) {
                _ if is_any => found.push(self.ends(End::Gone)),
                (Kind::Binding { inner: None, .. }, _) => {
                    let mut value = self.clone();
                    value.around.truncate(count);
                    found.extend(value.in_variable(pattern, by));
                }
                (Kind::AnyOf { options }, _) => {
                    let options = options.iter().map(|&option| (pattern.at(option), count));
                    todo.extend(options);
                }
                (Kind::Pattern { path: None, .. }, _) => match last {
                    Some(Around::Item(Some(item))) => match pattern.part_for(item) {
                        Some(part) => todo.push((part, count - 1)),
                        None => found.push(self.ends(End::Gone)),
                    },
                    Some(_) => found.push(self.ends(End::Lost)),
                    None => found.push(self.ends(End::Given(self.code))),
                },
                // Nobody waited for the task, so this says something else, such as whether it started.
                (Kind::Pattern { parts, .. }, _) if self.is_task() && parts.len() == 1 => {
                    todo.push((pattern.at(parts[0]), count));
                }
                _ if self.is_task() => found.push(self.ends(End::Gone)),
                (Kind::Pattern { parts, .. }, Some(true)) if is_in_other && parts.len() == 1 => {
                    todo.push((pattern.at(parts[0]), count - 1));
                }
                // This is the error of something else.
                (_, Some(false)) if is_in_other => {}
                // After `if let Ok(Err(e)) = timed`, nobody knows whether there was enough time.
                (_, Some(false)) if was_in_other => found.push(self.ends(End::Gone)),
                (_, Some(_)) => found.push(self.ends(End::Asked(self.code))),
                (_, None) => found.push(self.ends(End::Given(self.code))),
            }
        }
        found
    }

    /// Somebody puts it into the variables of `created`, with a `let` or an assignment.
    fn in_variable(&self, created: Code<'a>, by: Code<'a>) -> Vec<Next<'a>> {
        let Some(uses) = created.few_variable_uses(MAX_STEPS) else {
            return vec![self.ends(End::Lost)];
        };
        let is_assign = |code: Code<'a>| match code.parent().map(|parent| (parent, parent.kind())) {
            Some((parent, Kind::Assign { target, .. })) if parent.at(*target) == code => {
                Some(parent)
            }
            _ => None,
        };
        let assigns = uses.iter().filter_map(|&code| is_assign(code));
        let assigns: Vec<Code> = assigns.filter(|&assign| assign != by).collect();
        let used = |code: &Code<'a>| is_assign(*code).is_none();
        let uses: Vec<Code> = uses.iter().copied().filter(used).collect();
        if assigns.is_empty() {
            return self.used_at(uses, by, false);
        }
        let Some((order, _)) = by.order().filter(|_| assigns.len() <= MAX_ASSIGNS) else {
            return vec![self.ends(End::Lost)];
        };
        let tree = &by.source().tree;
        let changes = assigns.iter().chain([&by]).map(|code| code.place.node);
        let values = order.values(tree, changes);
        let is_same =
            |code: &Code<'a>| values.is_same(&order, tree, by.place.node, code.place.node);
        let (same, others): (Vec<Code>, Vec<Code>) = uses.into_iter().partition(is_same);
        let mut found = self.used_at(same, by, false);
        found.extend((!others.is_empty()).then_some(self.ends(End::Lost)));
        found
    }

    /// For `target = value`.
    pub fn assigned(&self, target: Code<'a>, by: Code<'a>) -> Vec<Next<'a>> {
        if target.text() == "_" {
            return vec![self.ends(End::Gone)];
        }
        let is_variable = matches!(target.kind(), Kind::Path { .. });
        if is_variable && !target.variables().is_empty() {
            return self.in_variable(target, by);
        }
        let Some(uses) = target.few_uses_of_place(MAX_USES) else {
            return vec![self.ends(End::Lost)];
        };
        let is_other = |code: &Code<'a>| {
            matches!(code.parent().map(Code::kind), Some(Kind::Assign { target, .. })
                if code.at(*target) == *code)
        };
        let mut found = self.used_by_owner(target, by);
        found.extend(match uses.iter().any(is_other) {
            true => vec![self.ends(End::Lost)],
            false => self.used_at(uses, by, false),
        });
        found
    }

    /// For `list.push(value)`. All other uses of the list after that have the value in it.
    pub fn in_list(&self, list: Code<'a>, by: Code<'a>) -> Vec<Next<'a>> {
        let mut value = self.clone();
        value.around.push(Around::Item(None));
        let is_store = |code: &Code<'a>| {
            let call = code.parent().filter(|call| call.receiver() == Some(*code));
            call == Some(by)
        };
        let Some(mut uses) = list.few_uses_of_place(MAX_USES) else {
            return vec![self.ends(End::Lost)];
        };
        uses.retain(|code| !is_store(code));
        let mut found = self.used_by_owner(list, by);
        found.extend(value.used_at(uses, by, true));
        found
    }

    /// After `x.job = value`, an `x.run()` can also use it.
    fn used_by_owner(&self, target: Code<'a>, by: Code<'a>) -> Vec<Next<'a>> {
        let is_used = target.has_owner_uses_after(by);
        is_used.then(|| self.ends(End::Lost)).into_iter().collect()
    }

    /// For the `Some(r)` in `while let Some(r) = tasks.join_next().await`. All of them had their turn
    /// after the loop. Without a loop, nobody knows which one this is.
    pub fn one_by_one(&mut self, condition: Code<'a>) -> bool {
        let Some(around @ Around::Next) = self.around.last_mut() else {
            return true;
        };
        *around = Around::Other;
        let is_it = |by: &Code<'a>| matches!(*by.kind(), Kind::While { condition: asked, .. } if by.at(asked) == condition);
        let Some(by) = condition.parent().filter(is_it) else {
            return false;
        };
        if let Some(run @ Run { at: None, .. }) = &mut self.ran {
            run.at = Some(Spot {
                code: by,
                is_direct: false,
                or: None,
            });
        }
        // A `while let Some(Ok(r))` ends at the first error.
        let pattern = condition.pattern();
        let can_miss = |code: &Code<'a>| match code.kind() {
            Kind::Pattern { path, .. } => path.is_some(),
            Kind::Literal(_) => true,
            _ => false,
        };
        self.inside.push(Inside {
            start: pattern,
            by,
            always: pattern.inside().filter(can_miss).count() == 1,
            again: None,
        });
        true
    }

    /// What a method of a list gives.
    pub fn by_list(mut self, call: Code<'a>) -> Vec<Next<'a>> {
        let next = match listed(call.name()).filter(|_| !call.is_own_method()) {
            Some(Listed::All) => self.at(call),
            Some(Listed::Next) => {
                self.around.pop();
                self.around.push(Around::Next);
                self.is_sure = false;
                self.at(call)
            }
            Some(Listed::Paired { first }) => {
                self.around.pop();
                self.around
                    .push(Around::Item(Some((usize::from(!first), 2))));
                self.around.push(Around::Item(None));
                self.at(call)
            }
            Some(Listed::Mapped) => return self.in_closure(call, true),
            Some(Listed::Asked) => return self.in_closure(call, false),
            Some(Listed::Size) => self.ends(End::Lost),
            // Somebody gets the futures, and can run them.
            None if self.is_waiting => self.given_to(call),
            None if call.is_own_method() => self.ends(End::Given(call)),
            None => self.ends(End::Lost),
        };
        vec![next]
    }

    /// The closure in a method such as `map` gets what is in the `Result` or the list. With `again`,
    /// the method gives a `Result` or a list again.
    pub fn in_closure(mut self, call: Code<'a>, again: bool) -> Vec<Next<'a>> {
        let last = call.args().last().copied();
        let closure = last.filter(|last| matches!(last.kind(), Kind::Closure { .. }));
        let Some((closure, param)) =
            closure.and_then(|closure| Some((closure, *closure.params().first()?)))
        else {
            // `r.and_then(identity)`
            return vec![match last.map(Code::name) {
                Some("identity") if !again => self.taken_out(call, call),
                _ => self.ends(End::Given(call)),
            }];
        };
        let around = self.around.pop();
        self.inside.push(Inside {
            start: closure,
            by: call,
            always: matches!(around, Some(Around::Item(_))),
            again: around.filter(|_| again),
        });
        self.is_direct = false;
        self.taken_by(param.pattern(), closure)
    }

    /// The value comes out of a function, a closure or an `async` block.
    pub fn comes_out(mut self, root: Code<'a>) -> Next<'a> {
        let last = self.last.map_or(self.code, |last| last.code);
        let Some(inside) = self.inside.pop_if(|inside| inside.start == root) else {
            self.is_direct = self.last.map_or(self.is_direct, |last| last.is_direct);
            return self.ends(End::Given(last));
        };
        if !inside.always_gets_to(last) {
            return self.ends(End::Lost);
        }
        self.around.extend(inside.again);
        self.last = None;
        self.at(inside.by)
    }
}
