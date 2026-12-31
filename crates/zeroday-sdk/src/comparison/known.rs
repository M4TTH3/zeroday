//! Everything that one function compares.
//!
//! Rules ask what is known about each piece of code, one after another. So this reads the
//! comparisons of a function once, and sorts them by the value that they are about. Most code is no
//! value that somebody compares, and that is clear after one look.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use zeroday_ast::{Answer, Kind, NodeId, Order, Passed};

use super::changed::{self, ChangedBy, ChangesIn, Harm, Since, Smaller, Step, Variable, steps_to};
use super::places::Places;
use super::questions::asked_by;
use super::ranges::in_loop;
use super::value::{Value, copies, starts_of};
use super::{Asked, Comparison, Side, Sign, without_borrow};
use crate::{Code, Condition};

/// Of thousands of comparisons before some code, only the last ones count. Otherwise the time would
/// grow with the square of a function.
const MAX_KNOWN: usize = 500;

/// What a function compares and what it changes. All rules share it, so it has no link to one.
#[derive(Debug, Default)]
pub(crate) struct Compared {
    all: Vec<Entry>,
    /// The comparisons that are about each value.
    about: HashMap<Value, HashMap<NodeId, AboutIn>>,
    /// What these values start with.
    variables: HashSet<String>,
    others: HashSet<NodeId>,
    /// See [`ChangedBy::plain`].
    plain: HashSet<Variable>,
    changes: OnceLock<ChangesIn>,
    places: OnceLock<Places>,
    harm: Harm,
    /// The changes that surely make a number smaller.
    smaller: OnceLock<HashSet<NodeId>>,
}

/// A comparison with one value on the left.
#[derive(Debug)]
struct Entry {
    code: NodeId,
    /// See [`Asked::since`].
    since: NodeId,
    sign: Sign,
    other: Option<NodeId>,
    /// The other side, and whether that gives something else each time.
    other_value: Option<(Value, bool)>,
    number: Option<u128>,
    /// Not for an `if small`, which is about a comparison in a `let` above.
    is_direct: bool,
}

/// The comparisons about one value that somebody asks in a function or in one closure.
#[derive(Debug, Default)]
struct AboutIn {
    /// The ones that are clear at each point, and whether each is about this value itself. If not,
    /// it is about a copy of it.
    at: HashMap<u32, Vec<(usize, bool)>>,
    passed: OnceLock<Passed>,
}

impl Entry {
    /// `None` if nobody can ask for the value on the left, or if the other side has no name.
    fn new(asked: &Asked, is_direct: bool) -> Option<Self> {
        let (other, number) = match (asked.left, asked.right) {
            (Side::Number(_), _) | (_, Side::LengthOf(_)) => return None,
            (_, Side::Code(code)) => (Some(without_borrow(code)), None),
            (_, Side::Number(number)) => (None, Some(number)),
        };
        Some(Entry {
            code: asked.code.place.node,
            since: asked.since.place.node,
            sign: asked.sign,
            other: other.map(|code| code.place.node),
            other_value: other.map(Value::of_other),
            number,
            is_direct,
        })
    }

    /// Says it for a rule. `code` is some code in the same file.
    fn shown<'a>(&self, code: Code<'a>) -> Comparison<'a> {
        Comparison {
            code: code.at(self.code),
            sign: self.sign,
            other: self.other.map(|other| code.at(other)),
            number: self.number,
        }
    }

    fn since_for<'v>(&self, value: &'v Value, sign: Sign) -> Since<'v> {
        Since {
            node: self.since,
            code: Some(self.code),
            value,
            sign,
        }
    }
}

impl Compared {
    /// Reads the comparisons of a function.
    pub fn of(function: Code) -> Self {
        let mut found = Compared::default();
        let is_root = |code: &Code| Order::is_root(code.kind()) && *code != function;
        let is_here = |code: &Code| code.function() == Some(function);
        let closures = function.inside().filter(is_root).filter(is_here);
        for root in std::iter::once(function).chain(closures) {
            let order = function.order_of(root.place.node);
            for (point, answer) in order.answers() {
                found.add(root, point, answer);
            }
            // `(n > 0).then(|| ..)`
            if let Some(asked) = root.runs_if() {
                found.add(root, Order::START, Answer::new(asked.place.node, true));
            }
        }
        found
    }

    /// Adds what an answer says that is clear at a point.
    fn add(&mut self, root: Code, point: u32, answer: Answer) {
        for condition in root.said_by(answer) {
            let is_direct = condition.code.place.node == answer.question;
            self.add_condition(root, point, condition, is_direct);
        }
    }

    fn add_condition(&mut self, root: Code, point: u32, condition: Condition, is_direct: bool) {
        for asked in asked_by(condition) {
            for asked in [asked, asked.turned()] {
                let Some(entry) = Entry::new(&asked, is_direct) else {
                    continue;
                };
                let (left, is_length) = match asked.left {
                    Side::Code(code) => (code, false),
                    Side::LengthOf(list) => (list, true),
                    Side::Number(_) => continue,
                };
                let is_operator = matches!(asked.code.kind(), Kind::Binary { .. });
                if is_operator && matches!(left.kind(), Kind::Path { .. }) {
                    self.plain.insert(changed::variable(left));
                }
                let number = self.all.len();
                self.all.push(entry);
                for (count, copy) in copies(left).enumerate() {
                    for start in starts_of(copy) {
                        match start.kind() {
                            Kind::Path { .. } => _ = self.variables.insert(start.text().to_owned()),
                            _ => _ = self.others.insert(start.place.node),
                        }
                    }
                    let value = Value::of(copy);
                    let value = if is_length { value.length() } else { value };
                    let about = self.about.entry(value).or_default();
                    let here = about.entry(root.place.node).or_default();
                    here.at.entry(point).or_default().push((number, count == 0));
                }
            }
        }
    }

    /// Everything that the function changes.
    pub fn changes(&self, function: Code) -> &ChangesIn {
        self.changes.get_or_init(|| changed::find(function))
    }

    /// The fields and stores of the function.
    pub fn places(&self, function: Code) -> &Places {
        self.places.get_or_init(|| Places::of(function))
    }

    /// What is known about some code in this function.
    pub fn comparisons<'a>(&self, code: Code<'a>, function: Code<'a>) -> Vec<Comparison<'a>> {
        let mut starts = copies(code).flat_map(starts_of);
        let is_compared = starts.any(|start| match start.kind() {
            Kind::Path { .. } => self.variables.contains(start.text()),
            _ => self.others.contains(&start.place.node),
        });
        if !is_compared && copies(code).all(|copy| in_loop(copy).is_empty()) {
            return Vec::new();
        }
        let smaller = self.smaller.get_or_init(|| self.smaller_in(function));
        self.known(code, function, Some(smaller))
    }

    /// The changes that surely make a number smaller. For a `count -= 1`, something has to say that
    /// it is not zero.
    fn smaller_in(&self, function: Code) -> HashSet<NodeId> {
        let all = self.changes(function).values().flatten();
        let all = all.filter(|change| change.is_smaller());
        let is_sure = |at: &NodeId| match Smaller::of(function.at(*at)) {
            Smaller::Always => true,
            Smaller::Never => false,
            Smaller::IfNotLess(number, by) => {
                let least = by.number();
                let by = Value::of(by);
                let mut known = self.known(number, function, None).into_iter();
                known.any(|one| {
                    let is_other = || one.other.is_some_and(|other| Value::of(other) == by);
                    let is_more = matches!(one.sign, Sign::AtLeast | Sign::More | Sign::Equal);
                    least.is_some_and(|least| one.least() >= Some(least))
                        || least == Some(1) && !one.allows(0)
                        || is_more && is_other()
                })
            }
        };
        all.map(|change| change.at).filter(is_sure).collect()
    }

    /// `smaller` is `None` if each change counts, also one that makes a number smaller.
    fn known<'a>(
        &self,
        code: Code<'a>,
        function: Code<'a>,
        smaller: Option<&HashSet<NodeId>>,
    ) -> Vec<Comparison<'a>> {
        let changed = ChangedBy {
            function,
            changes: self.changes(function),
            harm: &self.harm,
            smaller,
            plain: &self.plain,
        };
        let steps = steps_to(code);
        let own = Value::of(code);
        let mut found = Vec::new();
        let mut numbers = HashSet::new();
        for (count, copy) in copies(code).enumerate() {
            let value = Value::of(copy);
            // After `let i = n;`, a check of `n` is also about `i`, as long as nothing changes `n`.
            let never_changes = changed.never(&value);
            if count > 0 && !never_changes {
                continue;
            }
            let ranges = in_loop(copy).into_iter();
            let ranges = ranges.filter_map(|asked| Entry::new(&asked, true));
            let ranges = ranges.filter(|entry| is_so(entry, &own, &changed, &steps));
            found.extend(ranges.map(|entry| entry.shown(code)));
            let is_exact = |is_itself: bool| count == 0 && is_itself || never_changes;
            for (number, is_itself) in self.about(&value, &steps, function) {
                let entry = &self.all[number];
                if is_exact(is_itself) && is_so(entry, &own, &changed, &steps) {
                    numbers.insert(number);
                }
                // If not even a `<` is still so, that goes for all comparisons before this one too.
                let least = entry.since_for(&own, Sign::Less);
                if entry.is_direct && !changed.is_same(&least, &steps) {
                    break;
                }
            }
        }
        let mut numbers: Vec<usize> = numbers.into_iter().collect();
        numbers.sort_unstable();
        let mut seen = HashSet::new();
        let entries = numbers.into_iter().map(|number| &self.all[number]);
        // `if small && small` says it twice.
        let entries = entries.filter(|one| seen.insert((one.code, one.sign, one.other)));
        found.extend(entries.map(|entry| entry.shown(code)));
        found
    }

    /// The comparisons about a value that are clear in some code, from the last to the first.
    fn about<'s>(
        &'s self,
        value: &Value,
        steps: &'s [Step],
        function: Code<'s>,
    ) -> impl Iterator<Item = (usize, bool)> {
        let tree = &function.source().tree;
        let about = self.about.get(value);
        let all = steps.iter().flat_map(move |step| {
            let here = about.and_then(|about| about.get(&step.root)).into_iter();
            here.flat_map(move |here| {
                let sort = || step.order.passed(here.at.keys().copied());
                let points = here.passed.get_or_init(sort);
                let points = points.before(&step.order, tree, step.node);
                points.flat_map(|point| here.at[&point].iter().copied())
            })
        });
        all.take(MAX_KNOWN)
    }
}

/// Whether nothing changed one of the sides since the comparison. `own` is the value that somebody
/// asks for.
fn is_so(entry: &Entry, own: &Value, changed: &ChangedBy, steps: &[Step]) -> bool {
    let other = entry.other_value.as_ref();
    changed.is_same(&entry.since_for(own, entry.sign), steps)
        && other.is_none_or(|(other, is_once)| {
            let mut since = entry.since_for(other, entry.sign.turned());
            since.code = since.code.filter(|_| !is_once);
            changed.is_same(&since, steps)
        })
}
