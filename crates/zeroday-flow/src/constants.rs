//! Finds out what is `true` or `false` for sure, so that code that never runs is
//! left out. For a rule that is precise, it also finds which inputs are.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use zeroday_ast::Kind;

use crate::fields::Path;
use crate::graph::{Action, Call, StepId, Test, Value, Var};
use crate::site::Sites;
use crate::walk::Analysis;

/// Which inputs are `true` or `false` for sure. For `load(name, true)` that is
/// `[None, Some(true)]`. Empty if none are.
pub type FixedInputs = Vec<Option<bool>>;

/// Variables that are `true` or `false` for sure.
#[derive(Clone, Default)]
pub struct Constants(BTreeMap<Var, bool>);

impl Constants {
    fn set(&mut self, sites: &Sites, var: Var, from: &[Value]) {
        let value = match from {
            [value] => self.get(sites, *value),
            _ => None,
        };
        match value {
            Some(value) => self.0.insert(var, value),
            None => self.0.remove(&var),
        };
    }

    /// Whether a value is `true` or `false`, if that is known.
    fn get(&self, sites: &Sites, value: Value) -> Option<bool> {
        match value {
            Value::Fixed(known) => known,
            // `!ok` also reads `ok`, so only the plain name counts.
            Value::In(var, node, part) => {
                let is_name = matches!(sites.file().tree.kind(node), Kind::Path { .. })
                    && part == Path::WHOLE;
                self.0.get(&var).copied().filter(|_| is_name)
            }
        }
    }

    pub fn step(&mut self, sites: &Sites, action: &Action, inputs: &FixedInputs) {
        match action {
            Action::Input(var, number) => {
                if let Some(&Some(value)) = inputs.get(*number) {
                    self.0.insert(*var, value);
                }
            }
            Action::Set(var, from) => self.set(sites, *var, from),
            Action::Add(var, ..) | Action::Replace(var, ..) | Action::Make(var, _) => {
                self.0.remove(var);
            }
            Action::Call(call) => {
                for change in &call.changes {
                    self.0.remove(&change.var);
                }
            }
            // It is always new.
            Action::Given(..) => {}
        }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn join(&mut self, other: &Self) -> bool {
        let before = self.0.len();
        self.0.retain(|var, value| other.0.get(var) == Some(value));
        self.0.len() != before
    }

    pub fn branch(&self, sites: &Sites, test: &Test) -> bool {
        let known = self.get(sites, test.value);
        known.is_none_or(|known| test.yes.is_none_or(|yes| known == yes))
    }

    /// What a call is given.
    pub fn inputs(&self, sites: &Sites, call: &Call) -> FixedInputs {
        let known = call.args.iter().map(|&arg| self.get(sites, arg));
        let known: FixedInputs = known.collect();
        match known.iter().all(Option::is_none) {
            true => FixedInputs::new(),
            false => known,
        }
    }
}

/// Looks for calls with a fixed `true` or `false`.
pub struct InputFinder<'a> {
    pub sites: &'a Sites<'a>,
    pub inputs: &'a FixedInputs,
    /// The sets each function is called with, by its number.
    pub found: &'a mut HashMap<usize, BTreeSet<FixedInputs>>,
    /// How many sets are enough for one function.
    pub max: usize,
}

impl Analysis for InputFinder<'_> {
    type Fact = Constants;

    fn at_start(&mut self) -> Constants {
        Constants::default()
    }

    fn step(&mut self, fact: &mut Constants, step: StepId) {
        let step = self.sites.graph.step(step);
        if let Action::Call(call) = &step.action
            && let Some(targets) = self.sites.targets.get(&step.node)
        {
            let inputs = fact.inputs(self.sites, call);
            if !inputs.is_empty() {
                for &to in targets {
                    let found = self.found.entry(to).or_default();
                    if found.len() < self.max {
                        found.insert(inputs.clone());
                    }
                }
            }
        }
        fact.step(self.sites, &step.action, self.inputs);
    }

    fn join(&mut self, into: &mut Constants, other: Constants) -> bool {
        into.join(&other)
    }

    fn size(&self, fact: &Constants) -> usize {
        fact.len()
    }

    fn branch(&mut self, fact: &mut Constants, test: &Test) -> bool {
        fact.branch(self.sites, test)
    }
}
