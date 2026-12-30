//! Checks that a rule can ask where a value comes from.

mod support;

use support::messages;
use zeroday::sdk::{Code, FileCx, Findings, Kind};

/// What a rule gets for the input of `it(..)`. Empty if it gets nothing.
#[track_caller]
fn each(cases: &[(&str, &str)], ask: for<'a> fn(Code<'a>) -> Option<Code<'a>>) {
    for (body, expected) in cases {
        let code = format!(
            "mod git;
             pub struct Own;
             impl Own {{ fn context(&self) -> Name {{ Name }} fn ok(&self) -> bool {{ true }} }}
             pub async fn f(x: X, own: Own) -> Result<(), E> {{ {body}; Ok(()) }}"
        );
        let rule = move |cx: FileCx, out: &mut Findings| {
            let is_it =
                |code: Code| matches!(code.kind(), Kind::Call { .. }) && code.name() == "it";
            for call in cx.find(is_it) {
                out.report(call, ask(call.args()[0]).map_or("", Code::text));
            }
        };
        let found = messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [*expected], "{body}");
    }
}

#[test]
fn a_value_without_what_is_around_it() {
    let cases = [
        ("it(x)", "x"),
        ("it(&x)", "x"),
        ("it(&mut *x)", "x"),
        ("it(x?)", "x"),
        ("it(x.clone())", "x"),
        ("it(x.as_str().to_owned())", "x"),
        ("it(&x.unwrap().as_path().to_string_lossy())", "x"),
        ("it(x.await.map_err(E::from)?.into_inner())", "x"),
        ("it(x.context(\"a\")?)", "x"),
        ("it(x.wrap_err(\"a\").ok().expect(\"b\"))", "x"),
        ("it(x.inspect(|x| log(x)))", "x"),
        ("it(Arc::clone(&x))", "x"),
        ("it(std::rc::Rc::clone(&x))", "x"),
        ("it(x.name.clone())", "x.name"),
        ("it(&read(&x).await?.to_string())", "read(&x)"),
        // These can give something else.
        ("it(x.unwrap_or(1))", "x.unwrap_or(1)"),
        ("it(&x.unwrap_or_default())", "x.unwrap_or_default()"),
        ("it(x as u8)", "x as u8"),
        ("it(-x)", "-x"),
        ("it(!x)", "!x"),
        ("it(x.len())", "x.len()"),
        ("it(x.frobnicate())", "x.frobnicate()"),
        ("it(git::clone(x))", "git::clone(x)"),
        ("it(Some(x))", "Some(x)"),
        // Methods of the project with the same names.
        ("it(own.context())", "own.context()"),
        ("it(own.ok())", "own.ok()"),
    ];
    each(&cases, |code| Some(code.unwrapped()));
    let cases = [
        ("it(&x)", "x"),
        ("it(x as u8)", "x"),
        ("it(&(x.clone() as u8)? as &u64)", "x"),
        ("it(x as u8 + 1)", "x as u8 + 1"),
        ("it(u8::from(x))", "u8::from(x)"),
    ];
    each(&cases, |code| Some(code.without_casts()));
}

#[test]
fn what_a_variable_was_made_from() {
    let cases = [
        ("let a = x; it(a)", "x"),
        ("let a: X = read(x)?; it(a)", "read(x)?"),
        ("let mut a = x; a = y(); it(a)", "x"),
        ("if let Some(a) = x.next() { it(a) }", "x.next()"),
        ("while let Some(a) = x.next() { it(a) }", "x.next()"),
        ("let Some(a) = x else { return Err(E) }; it(a)", "x"),
        ("let (a, b) = x; it(b)", "x"),
        ("let X { a, .. } = x; it(a)", "x"),
        // The last one with this name.
        ("let a = x; let a = a.b; it(a)", "a.b"),
        // Not a variable, or not from a `let`.
        ("it(x)", ""),
        ("let a = x; it(a.b)", ""),
        ("let a = x; it(&a)", ""),
        ("let a; a = x; it(a)", ""),
        ("for a in x { it(a) }", ""),
        ("match x { a => it(a) }", ""),
        ("it(MAX)", ""),
    ];
    each(&cases, |code| code.made_from());
}
