use zeroday_ast::Kind;
use zeroday_flow::Function;

use crate::Code;

/// Code that you found by yourself, for [`Taint`](crate::Taint). Use it if a name is not
/// enough to say what you mean.
///
/// ```
/// use zeroday_sdk::{ProjectCx, Taint, any_of, call, inputs_of};
///
/// fn queries(cx: &ProjectCx) -> Taint {
///     let handlers = cx.find(|code| code.attributes().iter().any(|a| a.is_named("handler")));
///     let raw = cx.calls("Table::filter").into_iter();
///     let raw = raw.filter(|call| call.args().len() == 1);
///     Taint::new().source(inputs_of(handlers)).sink(any_of(raw))
/// }
/// ```
///
/// What it means depends on the code:
///
/// - A call or macro works as if you had named it, so `any_of(calls).arg(0)` is the first
///   argument of each.
/// - A function stands for every call to it.
/// - An input of a function can only be a source.
/// - With an `Assign`, it is about what is written there.
/// - Anything else is about its value, such as `user.name` or `a + b`.
///
/// The manifest says so if there is no code in it.
///
/// # Panics
///
/// If something has no value, such as a `use` or a `let`.
pub fn any_of<'a>(codes: impl IntoIterator<Item = Code<'a>>) -> Function {
    zeroday_flow::any_of(codes.into_iter().map(|code| {
        assert!(
            has_value(code.kind()),
            "this has no value: {}",
            code.outline()
        );
        code.place
    }))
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

/// Every input of these functions, without `self`. For example, those of all functions
/// with `#[handler]`. See [`any_of`].
///
/// # Panics
///
/// If something is not a function or closure.
pub fn inputs_of<'a>(functions: impl IntoIterator<Item = Code<'a>>) -> Function {
    zeroday_flow::inputs_of(functions.into_iter().map(|code| {
        let is_function = matches!(code.kind(), Kind::Function { .. } | Kind::Closure { .. });
        assert!(is_function, "this is not a function: {}", code.outline());
        code.place
    }))
}
