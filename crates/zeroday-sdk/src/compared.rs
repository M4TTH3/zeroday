use zeroday_ast::Kind;
use zeroday_flow::{Source, Taint};

use crate::{Code, ProjectCx, Route, value_of};

impl<'a> ProjectCx<'a> {
    /// Every `a == b`, `a != b` and `list.contains(a)` where one side is this data, or a part
    /// of it. This is how code asks whether something belongs to the visitor:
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
    /// # Panics
    ///
    /// The same as [`ProjectCx::taint`].
    pub fn compared_with(self, data: impl Into<Source>) -> Vec<Code<'a>> {
        self.assert_whole("compared_with");
        let all = self.find(|code| sides(code).is_some()).into_iter();
        let all: Vec<_> = all.filter_map(|code| Some((code, sides(code)?))).collect();
        if all.is_empty() {
            return Vec::new();
        }
        let sides = all.iter().flat_map(|&(_, sides)| sides);
        let ways = self.taint(Taint::new().source(data).sink(value_of(sides)));
        let ways = ways.iter().filter(|way| way.guesses() == 0);
        let reached: Vec<Code> = ways.map(Route::sink).collect();
        let has_data = |sides: &[Code; 2]| sides.iter().any(|side| reached.contains(side));
        let compared = all.into_iter().filter(|(_, sides)| has_data(sides));
        compared.map(|(code, _)| code).collect()
    }
}

/// The two values that some code compares.
fn sides(code: Code<'_>) -> Option<[Code<'_>; 2]> {
    let (left, right) = match code.kind() {
        Kind::Binary { op, left, right } if matches!(code.text_of(*op), "==" | "!=") => {
            (*left, *right)
        }
        Kind::MethodCall { receiver, args, .. }
            if matches!(code.name(), "contains" | "contains_key" | "eq") =>
        {
            (*receiver, *args.first()?)
        }
        _ => return None,
    };
    Some([code.at(left), code.at(right)])
}
