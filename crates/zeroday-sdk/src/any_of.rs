use zeroday_ast::Kind;
use zeroday_flow::{Function, Source, ValueOf};

use crate::Code;

/// Code that you found by yourself, for [`Taint`](crate::Taint). Use it if a name is not
/// enough to say what you mean.
///
/// ```
/// use zeroday_sdk::{Kind, ProjectCx, Taint, any_of, inputs_of};
///
/// fn queries(cx: &ProjectCx) -> Taint {
///     let handlers = cx.find(|code| code.attributes().iter().any(|a| a.is_named("handler")));
///     let raw = cx.find(|code| matches!(code.kind(), Kind::Function { .. }));
///     let raw = raw.into_iter().filter(|function| function.name().ends_with("_raw"));
///     Taint::new().source(inputs_of(handlers)).sink(any_of(raw).arg(0))
/// }
/// ```
///
/// What it means depends on the code:
///
/// - A call or macro works as if you had named it, so `any_of(calls).arg(0)` is the first
///   argument of each.
/// - A function stands for every call to it, also if nobody wrote down the type in
///   `x.run_raw(..)`. The calls that [`ProjectCx::calls`](crate::ProjectCx::calls) finds
///   are only those where the name is clear, so it is better to look for the function.
/// - An input of a function can only be a source.
/// - The field of a type stands for every use of it, as with [`field`](crate::field). A
///   constant or `static` also does, but not as a sink.
/// - With an `Assign`, it is about what is written there.
/// - As a `trusted_check`, an `a == b` or `a != b` is about both sides, where they are the
///   same. See [`ProjectCx::compared_with`](crate::ProjectCx::compared_with). An `a > b` makes
///   nothing safe there. For that, use [`value_of`] with [`Code::comparisons`].
/// - Anything else is about its value, such as `user.name` or `a + b`.
/// - What has no value, such as a `use` or a `let`, is left out.
///
/// The manifest says so if nothing is left for a source or a sink.
#[track_caller]
pub fn any_of<'a>(codes: impl IntoIterator<Item = Code<'a>>) -> Function {
    let codes = codes.into_iter().filter(|code| {
        let is_named = matches!(code.kind(), Kind::FieldDef { .. } | Kind::Global { .. });
        is_named || has_value(code.kind())
    });
    zeroday_flow::any_of(codes.map(|code| code.place))
}

/// What some code gives. For [`Taint`](crate::Taint), if [`any_of`] is about something else:
///
/// - As a sink, `any_of(calls)` is about what goes into a call. This is about what comes out.
/// - As a sink, `any_of(functions)` is about every call. This is about what the function
///   returns, such as the text of a web page. Errors only count with
///   [`Taint::through_errors`](crate::Taint::through_errors).
///
/// ```
/// use zeroday_sdk::{ProjectCx, Taint, value_of, web_request_params};
///
/// fn pages(cx: &ProjectCx) -> Taint {
///     let pages = cx.find(|code| code.attributes().iter().any(|a| a.is_named("page")));
///     Taint::new().source(web_request_params()).sink(value_of(pages))
/// }
/// ```
#[track_caller]
pub fn value_of<'a>(codes: impl IntoIterator<Item = Code<'a>>) -> ValueOf {
    let codes = codes.into_iter().filter(|code| has_value(code.kind()));
    zeroday_flow::value_of(codes.map(|code| code.place))
}

fn has_value(code: &Kind) -> bool {
    !matches!(
        code,
        Kind::File { .. }
            | Kind::Module { .. }
            | Kind::Import { .. }
            | Kind::TypeDef { .. }
            | Kind::FieldDef { .. }
            | Kind::Variant { .. }
            | Kind::TypeAlias { .. }
            | Kind::Interface { .. }
            | Kind::Impl { .. }
            | Kind::Global { .. }
            | Kind::Attribute { .. }
            | Kind::Let { .. }
            | Kind::Arm { .. }
            | Kind::Return { .. }
            | Kind::Break { .. }
            | Kind::Continue { .. }
            | Kind::NamedType { .. }
    )
}

/// Every input of these functions and closures, without `self`. For example, those of all
/// functions with `#[handler]`. Anything else in there is left out.
///
/// The manifest says so if there is no function in it. See [`any_of`].
#[track_caller]
pub fn inputs_of<'a>(functions: impl IntoIterator<Item = Code<'a>>) -> Source {
    let is_function =
        |code: &Code| matches!(code.kind(), Kind::Function { .. } | Kind::Closure { .. });
    let functions = functions.into_iter().filter(is_function);
    zeroday_flow::inputs_of(functions.map(|code| code.place))
}
