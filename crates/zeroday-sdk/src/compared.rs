mod values;

use std::collections::{HashMap, HashSet};

use zeroday_ast::{Certainty, Kind};
use zeroday_flow::{Source, Taint};

use crate::{Code, ProjectCx, Route, value_of};

impl<'a> ProjectCx<'a> {
    /// Every `a == b`, `a != b`, `a.eq(b)`, `a.ne(b)`, `list.contains(a)` and `assert_eq!(a, b)`
    /// where one side is this data, or a part of it. This is how code asks whether something
    /// belongs to the visitor:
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
    /// That is also so for an `is_owner(&invoice, user: &User)` with `input_of_type`, because
    /// `is_owner(&invoice, &load_user(form.id))` is about another user. A handler that nobody
    /// calls has the visitor. But after `let user = session(&request)?`, this does not know that
    /// it is the visitor either. If some code of a project gets the user that way, ask for both:
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind, ProjectCx, any_of};
    ///
    /// fn owner_checks<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let is_input = |code: Code| matches!(code.kind(), Kind::Param { .. });
    ///     let mut visitors = cx.find(|code| is_input(code) && code.has_type("crate::User"));
    ///     visitors.extend(cx.calls("crate::auth::session"));
    ///     cx.compared_with(any_of(visitors))
    /// }
    /// ```
    ///
    /// It also has the calls of a function that only compares two of its inputs, such as
    /// `same(invoice.owner, user.id)`, or an `owns(&invoice, &user)?` that gives
    /// `Ok(invoice.owner == user.id)`.
    ///
    /// Some code asks for the owner in a way that we do not follow, so it is still reported:
    ///
    /// - `find(id).filter(|invoice| invoice.owner == user.id)`, and other closures that a
    ///   library calls
    /// - `owns(&request.invoice, &user)?`, as only a variable can be the whole invoice
    /// - `let (owner, invoice) = find(id)`, where the owner is no part of the invoice
    /// - `matches!(owns(&invoice, &user), Ok(true))` and a `match` with such a pattern, but a
    ///   `match owns(&invoice, &user)?` with `true` is fine
    /// - `let owner = invoice.owner.unwrap()`, but `let Some(owner) = invoice.owner` is fine
    /// - a function with `return Ok(true)` before the comparison
    /// - `debug_assert_eq!`, which is not in a release build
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
        let all = self.find(|code| !sides(code).is_empty()).into_iter();
        let all = all.flat_map(|code| sides(code).into_iter().map(move |sides| (code, sides)));
        let all: Vec<(Code, [Code; 2])> = all.collect();
        if all.is_empty() {
            // Nothing follows the data then, but a typo in it is still one.
            let taint = Taint::new().source(data);
            let unused = zeroday_flow::unused_names(self.project(), &taint).into_iter();
            let owned = unused.map(|(setting, name)| (setting.to_owned(), name));
            self.run.note(|notes| notes.unused.extend(owned));
            return Vec::new();
        }
        let helpers: Vec<_> = all.iter().flat_map(|&(code, _)| self.asked(code)).collect();
        let sides = all.iter().flat_map(|&(_, sides)| sides);
        let given = helpers.iter().flat_map(|helper| helper.given);
        let reached = self.always_reached(data.into(), sides.chain(given).collect());
        let has_data = |sides: &[Code; 2]| sides.iter().any(|side| reached.contains(side));
        let compared = all.into_iter().filter(|(_, sides)| has_data(sides));
        let mut found: Vec<Code> = compared.map(|(code, _)| code).collect();
        // One macro can compare several things.
        found.dedup();
        // For `owns(&invoice, &user)`, the comparison in there says whether it is about the data.
        let known: HashSet<Code> = found.iter().copied().collect();
        found.retain(|&comparison| self.is_about_variables(comparison));
        let helpers = helpers.into_iter().filter(|helper| match helper.has_parts {
            true => known.contains(&helper.comparison),
            false => has_data(&helper.given),
        });
        found.extend(helpers.map(|helper| helper.call));
        found
    }

    /// The calls that ask for exactly this comparison, as `same(invoice.owner, user.id)` does
    /// after `fn same(a: u64, b: u64) -> bool { a == b }`.
    fn asked(self, comparison: Code<'a>) -> Vec<Asked<'a>> {
        let Some((function, inputs, is_wrapped)) = only_compares(comparison) else {
            return Vec::new();
        };
        let has_parts = inputs.iter().any(|input| input.is_part);
        // The flow already looks into a function that gives a plain yes or no.
        if has_parts && !is_wrapped {
            return Vec::new();
        }
        let calls = function.sure_callers().into_iter();
        let asked = calls.filter_map(|call| {
            let pairs = call.args_for(function);
            let given = |input: &Input<'a>| {
                let pair = pairs.iter().find(|(param, _)| *param == input.param);
                let given = pair.map(|&(_, given)| given)?;
                (!input.is_part || is_all_of_one(given)).then_some(given)
            };
            // The `ne` of a type says the opposite.
            if call.name() == "ne" {
                return None;
            }
            Some(Asked {
                call,
                comparison,
                given: [given(&inputs[0])?, given(&inputs[1])?],
                has_parts,
            })
        });
        asked.collect()
    }

    /// Whether each caller of an `owns(&invoice, &user)?` gives it whole variables. The `user` in
    /// `owns(&invoice, &load(id))?` is another one than the visitor. Then only the calls count
    /// that are fine, see [`ProjectCx::asked`].
    fn is_about_variables(self, comparison: Code<'a>) -> bool {
        let gives = |function: Code<'a>| function.result()?.type_of();
        let function = comparison.function().filter(|function| {
            let ty = gives(*function);
            ty.is_some_and(|ty| ty.args.first().is_some_and(|inside| inside.name == "bool"))
        });
        let Some(function) = function else {
            return true;
        };
        // Those where it only reads a part, as in `user.id`.
        let sides = sides(comparison).into_iter().flatten().map(Code::unwrapped);
        let read = sides.flat_map(|side| side.inside().filter(move |code| *code != side));
        let read: Vec<Code> = read.filter_map(Code::created_by).collect();
        let calls = function.sure_callers().into_iter();
        let mut given = calls.flat_map(|call| call.args_for(function));
        given.all(|(param, given)| !read.contains(&param) || is_all_of_one(given))
    }

    /// The code that has the data whoever calls the function it is in.
    fn always_reached(self, data: Source, codes: Vec<Code<'a>>) -> HashSet<Code<'a>> {
        /// Through how many functions the data can come. Each needs another look at everything.
        const MAX_LEVELS: usize = 8;

        // For each code with the data, the input that brings it, if it is from a caller.
        let mut reached: HashMap<Code, Option<Code>> = HashMap::new();
        // For each such input, what the callers give it. `None` if we cannot tell.
        let mut given: HashMap<Code, Vec<Option<Code>>> = HashMap::new();
        let mut sources: HashSet<Code> = HashSet::new();
        let mut open = codes.clone();
        for _ in 0..MAX_LEVELS {
            if open.is_empty() {
                break;
            }
            let taint = Taint::new().source(data.clone());
            let ways = self.taint(taint.sink(value_of(open.drain(..))));
            for way in ways.iter().filter(|way| way.guesses() == 0) {
                // A `user: &User` only is the visitor if each caller gives the visitor.
                let source = way.source();
                let is_given = is_from_callers(source);
                if !is_given {
                    sources.insert(source);
                }
                let input = input_of(way).or(is_given.then_some(source));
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
        // The data gets there, but only counts if nothing else does.
        let is_data = |code: Code<'a>| sources.contains(&code);
        let all = codes.iter().chain(given.values().flatten().flatten());
        let all: HashSet<Code> = all
            .copied()
            .filter(|one| reached.contains_key(one))
            .collect();
        let inputs = all.into_iter();
        let known = values::Known::default();
        let inputs =
            inputs.filter_map(|one| Some((one, values::inputs_of(one, &is_data, &known)?)));
        let inputs: HashMap<Code, Vec<Code>> = inputs.collect();
        // Without the inputs that somebody gives other data, until none is left. This way,
        // a function that calls itself is no problem.
        loop {
            let has_data = |code: &Option<Code>| {
                let inputs = code.and_then(|code| inputs.get(&code));
                inputs.is_some_and(|inputs| inputs.iter().all(|input| given.contains_key(input)))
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
            let inputs = inputs.get(code);
            inputs.is_some_and(|inputs| inputs.iter().all(|input| given.contains_key(input)))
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

/// A call of a function that only compares its inputs.
struct Asked<'a> {
    call: Code<'a>,
    /// The code in that function.
    comparison: Code<'a>,
    given: [Code<'a>; 2],
    /// Whether it compares something like `invoice.owner`, and not the inputs themselves.
    has_parts: bool,
}

/// An input that a function compares.
struct Input<'a> {
    param: Code<'a>,
    /// Whether that is a field of it.
    is_part: bool,
}

/// The function that some code is in, if a yes from it says that two inputs are the same, and it
/// has no others. Then what it compares, and whether the answer is in an `Ok` or `Some`.
fn only_compares<'a>(comparison: Code<'a>) -> Option<(Code<'a>, [Input<'a>; 2], bool)> {
    let is_same = match comparison.kind() {
        Kind::Binary { op, .. } => comparison.text_of(*op) == "==",
        Kind::MethodCall { .. } => comparison.name() != "ne",
        _ => false,
    };
    let function = comparison.function().filter(|_| is_same)?;
    let params = function.params();
    if params.len() != 2 || !matches!(function.kind(), Kind::Function { .. }) {
        return None;
    }
    let [left, right] = *sides(comparison).first()?;
    let inputs = [input_in(left, &params)?, input_in(right, &params)?];
    // `a == b && c` is only a yes if `a == b` is one.
    let mut code = comparison;
    let mut is_wrapped = false;
    loop {
        let around = code.parent()?;
        match around.kind() {
            _ if around == function => break,
            Kind::Binary { op, .. } if !is_wrapped && around.text_of(*op) == "&&" => {}
            Kind::Call { .. } if !is_wrapped && matches!(around.name(), "Ok" | "Some") => {
                is_wrapped = true;
            }
            Kind::Block { value, .. } if value.map(|value| around.at(value)) == Some(code) => {}
            _ => return None,
        }
        code = around;
    }
    let mut inside = function.inside();
    let has_other = inside.any(|code| matches!(code.kind(), Kind::Return { .. }));
    let is_apart = inputs[0].param != inputs[1].param;
    (is_apart && !has_other).then_some((function, inputs, is_wrapped))
}

/// For `a` or `a.owner`, where `a` is an input that never changes.
fn input_in<'a>(side: Code<'a>, params: &[Code<'a>]) -> Option<Input<'a>> {
    let side = side.unwrapped();
    let (of, is_part) = match side.kind() {
        Kind::Field { of, .. } => (side.at(*of).unwrapped(), true),
        _ => (side, false),
    };
    let param = of.created_by()?;
    let is_plain = match *param.kind() {
        Kind::Param { pattern, .. } => {
            let pattern = param.at(pattern);
            matches!(pattern.kind(), Kind::Binding { .. }) && !pattern.text().starts_with("mut ")
        }
        _ => false,
    };
    (is_plain && params.contains(&param)).then_some(Input { param, is_part })
}

/// Whether some code is a variable with a whole value. After `let invoice = order.invoice`, who
/// has the `invoice` says nothing about the `order`.
fn is_all_of_one(given: Code) -> bool {
    let given = given.unwrapped();
    let all = given.each_created_by();
    let is_whole = |by: Code| match *by.kind() {
        Kind::Param { .. } => true,
        Kind::Let {
            pattern,
            value: Some(value),
            ..
        } => {
            let value = by.at(value).unwrapped();
            matches!(by.at(pattern).kind(), Kind::Binding { .. })
                && !matches!(value.kind(), Kind::Field { .. })
        }
        _ => false,
    };
    matches!(given.kind(), Kind::Path { .. }) && !all.is_empty() && all.into_iter().all(is_whole)
}

/// The input that brings the data into the function where a way ends. `None` if the data is from
/// that function, or if something that it calls gave it.
fn input_of<'a>(way: &Route<'a>) -> Option<Code<'a>> {
    let function = way.sink().function()?;
    let inputs = function.params();
    let mut steps = way.steps().iter().skip(1).rev();
    steps.find(|step| inputs.contains(step)).copied()
}

/// Whether some code is an input of a function that something in the project calls.
fn is_from_callers(input: Code) -> bool {
    let function = input
        .function()
        .filter(|_| matches!(input.kind(), Kind::Param { .. }));
    function.is_some_and(|function| {
        function.params().contains(&input) && !function.callers_with(Certainty::OneOfFew).is_empty()
    })
}

/// The two values that some code compares. A macro can have several of these.
fn sides(code: Code<'_>) -> Vec<[Code<'_>; 2]> {
    let (left, right) = match code.kind() {
        Kind::Binary { op, left, right } if matches!(code.text_of(*op), "==" | "!=") => {
            (*left, *right)
        }
        Kind::MethodCall { receiver, args, .. }
            if matches!(code.name(), "contains" | "contains_key" | "eq" | "ne") =>
        {
            match args.first() {
                Some(first) => (*receiver, *first),
                None => return Vec::new(),
            }
        }
        Kind::Macro { .. } => return code.same_after_macro(),
        _ => return Vec::new(),
    };
    vec![[code.at(left), code.at(right)]]
}
