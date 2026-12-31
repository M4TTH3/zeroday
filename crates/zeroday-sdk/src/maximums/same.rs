//! Finds the places of a function where a number is still the same as at a check.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use zeroday_ast::Kind;

use super::names::Name;
use crate::Code;
use crate::comparison::{ChangedIn, Harmful, Harmless, Step, Version, steps_to};

/// The uses of a number by the value that it has there.
type ByVersion<'a> = Rc<HashMap<Version, Rc<Vec<Code<'a>>>>>;

/// What changes in a function. Many checks can be about one number, so this keeps all answers.
pub(super) struct Same<'a> {
    function: Code<'a>,
    changed: Rc<ChangedIn>,
    steps: RefCell<HashMap<Code<'a>, Rc<Vec<Step>>>>,
    changes: RefCell<HashMap<(Name<'a>, Harmless), Arc<Harmful>>>,
    uses: RefCell<HashMap<(Name<'a>, Harmless, bool), ByVersion<'a>>>,
}

impl<'a> Same<'a> {
    pub fn new(function: Code<'a>, changed: Rc<ChangedIn>) -> Self {
        Same {
            function,
            changed,
            steps: RefCell::default(),
            changes: RefCell::default(),
            uses: RefCell::default(),
        }
    }

    /// Everything that can harm what is known about a number.
    pub fn changes(&self, name: &Name<'a>, harmless: Harmless) -> Arc<Harmful> {
        let key = (name.clone(), harmless);
        if let Some(known) = self.changes.borrow().get(&key) {
            return Arc::clone(known);
        }
        let found = self
            .changed
            .harmful(self.function, &(&key.0).into(), harmless);
        let mut all = self.changes.borrow_mut();
        all.insert(key, Arc::clone(&found));
        found
    }

    /// Whether nothing harmed a number between two places. Every way to `at` has to go through
    /// `since`.
    pub fn is_same(&self, changes: &Harmful, since: Code<'a>, at: Code<'a>) -> bool {
        changes.never() || {
            let [since, at] = [since, at].map(|code| self.steps(code));
            let since = since.first();
            since.is_some_and(|since| changes.is_same(self.function, since, &at))
        }
    }

    /// The ones of these uses where nothing harmed a number since then. They can also be uses of the
    /// list that the number is the length of, and then `is_list` says so.
    pub fn uses_since(
        &self,
        name: &Name<'a>,
        harmless: Harmless,
        since: Code<'a>,
        (all, is_list): (&Rc<Vec<Code<'a>>>, bool),
    ) -> Rc<Vec<Code<'a>>> {
        let changes = self.changes(name, harmless);
        if changes.never() {
            return all.clone();
        }
        let key = (name.clone(), harmless, is_list);
        let known = self.uses.borrow().get(&key).cloned();
        let by_version = known.unwrap_or_else(|| {
            let found = Rc::new(self.by_version(&changes, all));
            self.uses.borrow_mut().insert(key, Rc::clone(&found));
            found
        });
        let since = self.steps(since);
        let since = since.first();
        let version = since.and_then(|since| changes.version(self.function, since));
        let uses = version.and_then(|version| by_version.get(&version));
        uses.cloned().unwrap_or_default()
    }

    fn by_version(
        &self,
        changes: &Harmful,
        uses: &[Code<'a>],
    ) -> HashMap<Version, Rc<Vec<Code<'a>>>> {
        let mut found: HashMap<Version, Vec<Code>> = HashMap::new();
        for &one in uses {
            // In `count = other`, it is already the new one.
            let steps = self.steps(assignment_to(one).unwrap_or(one));
            let versions = steps.iter();
            let versions = versions.filter_map(|step| changes.version(self.function, step));
            for version in versions {
                found.entry(version).or_default().push(one);
            }
        }
        let found = found.into_iter();
        found
            .map(|(version, all)| (version, Rc::new(all)))
            .collect()
    }

    fn steps(&self, code: Code<'a>) -> Rc<Vec<Step>> {
        if let Some(known) = self.steps.borrow().get(&code) {
            return Rc::clone(known);
        }
        let found = Rc::new(steps_to(code));
        let mut all = self.steps.borrow_mut();
        all.insert(code, Rc::clone(&found));
        found
    }
}

/// The `count = other` for the `count` in it, also in `(count, size) = others`.
fn assignment_to(target: Code<'_>) -> Option<Code<'_>> {
    /// So that strange code does not take forever.
    const MAX_AROUND: usize = 9;

    let mut last = target;
    for next in target.around().take(MAX_AROUND) {
        match *next.kind() {
            Kind::Assign { target, .. } if next.at(target) == last => return Some(next),
            Kind::List { .. } | Kind::Other { .. } | Kind::Unary { .. } => last = next,
            _ => break,
        }
    }
    None
}
