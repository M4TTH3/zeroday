use std::collections::{HashMap, HashSet};

use zeroday_ast::{Certainty, Kind};
use zeroday_flow::{Source, Taint};

use crate::{Code, ProjectCx, Route, value_of};

impl<'a> ProjectCx<'a> {
    /// Every `a == b`, `a != b`, `a.eq(b)`, `a.ne(b)` and `list.contains(a)` where one side is
    /// this data, or a part of it. This is how code asks whether something belongs to the
    /// visitor:
    ///
    /// ```
    /// use zeroday_sdk::{ProjectCx, Taint, any_of, call, input_of_type};
    ///
    /// fn invoices(cx: &ProjectCx) -> Taint {
    ///     let owner_checks = cx.compared_with(input_of_type("crate::auth::User"));
    ///     Taint::new()
    ///         .source(call("crate::db::find_invoice"))
    ///         .sink(call("crate::mail::send"))
    ///         // After `if invoice.owner != user.id { return; }`, the `invoice` is fine.
    ///         .trusted_check_of_part(any_of(owner_checks))
    /// }
    /// ```
    ///
    /// The data has to get there for sure. In `invoice.is_paid == true` it does not, also if
    /// the `invoice` came from a `find(user.id)` that we cannot read.
    ///
    /// If a function such as `check(&invoice, id)` compares its input, each of its callers has
    /// to give it the data. Otherwise a `check(&invoice, form.id)` would count too.
    ///
    /// The comparison has to say yes on each way to the sink. After
    /// `if invoice.owner != user.id && !user.is_admin { return; }` an admin gets there without
    /// it, so that is still reported. Only you know whether an admin may do that. If so, say it
    /// in the text of the issue, or leave the place out in `check_project`.
    ///
    /// # Panics
    ///
    /// The same as [`ProjectCx::taint`].
    pub fn compared_with(self, data: impl Into<Source>) -> Vec<Code<'a>> {
        self.assert_whole("compared_with");
        let all = self.find(|code| sides(code).is_some()).into_iter();
        let all: Vec<_> = all.filter_map(|code| Some((code, sides(code)?))).collect();
        if all.is_empty() {
            // Nothing follows the data then, but a typo in it is still one.
            let taint = Taint::new().source(data);
            let unused = zeroday_flow::unused_names(self.project(), &taint).into_iter();
            let owned = unused.map(|(setting, name)| (setting.to_owned(), name));
            self.run.note(|notes| notes.unused.extend(owned));
            return Vec::new();
        }
        let sides = all.iter().flat_map(|&(_, sides)| sides);
        let reached = self.always_reached(data.into(), sides.collect());
        let has_data = |sides: &[Code; 2]| sides.iter().any(|side| reached.contains(side));
        let compared = all.into_iter().filter(|(_, sides)| has_data(sides));
        compared.map(|(code, _)| code).collect()
    }

    /// The code that has the data whoever calls the function it is in.
    fn always_reached(self, data: Source, codes: Vec<Code<'a>>) -> HashSet<Code<'a>> {
        /// Through how many functions the data can come. Each needs another look at everything.
        const MAX_LEVELS: usize = 8;

        // For each code with the data, the input that brings it, if it is from a caller.
        let mut reached: HashMap<Code, Option<Code>> = HashMap::new();
        // For each such input, what the callers give it. `None` if we cannot tell.
        let mut given: HashMap<Code, Vec<Option<Code>>> = HashMap::new();
        let mut open = codes.clone();
        for _ in 0..MAX_LEVELS {
            if open.is_empty() {
                break;
            }
            let taint = Taint::new().source(data.clone());
            let ways = self.taint(taint.sink(value_of(open.drain(..))));
            for way in ways.iter().filter(|way| way.guesses() == 0) {
                let input = input_of(way);
                // If there is also a way without a caller, that one is enough.
                let known = reached.entry(way.sink()).or_insert(input);
                *known = known.and(input);
                let Some(input) = input.filter(|input| !given.contains_key(input)) else {
                    continue;
                };
                let args = self.given_to(input);
                open.extend(args.iter().flatten());
                given.insert(input, args);
            }
            open.retain(|code| !reached.contains_key(code));
        }
        // Without the inputs that somebody gives other data, until none is left. This way,
        // a function that calls itself is no problem.
        loop {
            let has_data = |code: &Option<Code>| {
                let input = code.and_then(|code| reached.get(&code).copied());
                input.is_some_and(|input| input.is_none_or(|input| given.contains_key(&input)))
            };
            let wrong = given.iter().filter(|(_, args)| !args.iter().all(has_data));
            let wrong: Vec<Code> = wrong.map(|(input, _)| *input).collect();
            if wrong.is_empty() {
                break;
            }
            wrong.iter().for_each(|input| drop(given.remove(input)));
        }
        let mut found: HashSet<Code> = codes.into_iter().collect();
        found.retain(|code| {
            let input = reached.get(code);
            input.is_some_and(|input| input.is_none_or(|input| given.contains_key(&input)))
        });
        found
    }

    /// What each caller of a function gives for one of its inputs.
    fn given_to(self, input: Code<'a>) -> Vec<Option<Code<'a>>> {
        let Some(function) = input.function() else {
            return vec![None];
        };
        // Also those through a trait, but not each call where only the name is the same.
        let calls = function.callers_with(Certainty::OneOfFew);
        if calls.is_empty() {
            return vec![None];
        }
        let given = calls.into_iter().map(|call| {
            let mut pairs = call.args_for(function).into_iter();
            let pair = pairs.find(|(other, _)| *other == input);
            pair.map(|(_, given)| given)
        });
        given.collect()
    }
}

/// The input that brings the data into the function where a way ends. `None` if the data is from
/// that function, or if something that it calls gave it.
fn input_of<'a>(way: &Route<'a>) -> Option<Code<'a>> {
    let function = way.sink().function()?;
    let inputs = function.params();
    let mut steps = way.steps().iter().skip(1).rev();
    steps.find(|step| inputs.contains(step)).copied()
}

/// The two values that some code compares.
fn sides(code: Code<'_>) -> Option<[Code<'_>; 2]> {
    let (left, right) = match code.kind() {
        Kind::Binary { op, left, right } if matches!(code.text_of(*op), "==" | "!=") => {
            (*left, *right)
        }
        Kind::MethodCall { receiver, args, .. }
            if matches!(code.name(), "contains" | "contains_key" | "eq" | "ne") =>
        {
            (*receiver, *args.first()?)
        }
        _ => return None,
    };
    Some([code.at(left), code.at(right)])
}
