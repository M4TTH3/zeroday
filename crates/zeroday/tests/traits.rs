//! Checks what a rule sees of the traits of a project.

mod support;

use support::answers;
use zeroday::sdk::{Certainty, Code, ProjectCx};

/// Without a type that has the trait, as in a library, a call to its method went nowhere.
#[test]
fn a_call_through_a_trait_goes_to_the_method_in_it() {
    let mail = "pub trait Mail { fn send(&self); }";
    let one = "pub struct Db; impl Mail for Db { fn send(&self) {} }";
    let two = "pub struct Web; impl Mail for Web { fn send(&self) {} }";
    let all = "pub fn all(mail: &dyn Mail) { mail.send(); }";
    let own = "pub fn own(db: &Db) { db.send(); }";
    let unclear = "pub fn unclear() { lib::load().send(); }";
    let trait_only = "Some(Sure) definitions [Mail::send] sure [Mail::send] possible [Mail::send]";
    let guess = "Some(SameName) definitions [] sure [] possible [Mail::send]";
    let guess_of_db = "Some(SameName) definitions [] sure [] possible [Db::send]";
    let with_two = "Some(Sure) definitions [Mail::send] sure [] possible [Db::send, Web::send]";
    let of_db = "None definitions [Db::send] sure [Db::send] possible [Db::send]";
    let with_body = "pub trait Mail { fn send(&self) {} }";
    for (code, expected) in [
        (format!("{mail} {all}"), trait_only),
        (format!("{with_body} {all}"), trait_only),
        (format!("{mail} {unclear}"), guess),
        (format!("{mail} {one} {unclear}"), guess_of_db),
        (format!("{mail} {one} {two} {all}"), with_two),
        (format!("{mail} {one} {own}"), of_db),
    ] {
        let ask = |cx: &ProjectCx| {
            let send = cx.definitions_of("crate::Mail::send")[0];
            let names = |all: Vec<Code>| {
                let mut names: Vec<String> =
                    all.iter().flat_map(|code| code.full_names()).collect();
                names.sort();
                let names = names.join(", ");
                format!("[{}]", names.replace("my_app::", ""))
            };
            let about = |call: Code| {
                let how: Option<Certainty> = call.goes_to(send);
                let definitions = names(call.definitions());
                let sure = names(call.sure_targets());
                let possible = names(call.possible_targets());
                format!("{how:?} definitions {definitions} sure {sure} possible {possible}")
            };
            cx.method_calls("send").into_iter().map(about).collect()
        };
        assert_eq!(answers(&code, ask), [expected], "{code}");
    }
}

#[test]
fn a_method_leads_to_the_one_in_the_trait() {
    let code = "pub trait Mail {\n /// Sends it.\n fn send(&self); fn other(&self) {} }
        pub struct Db; impl Mail for Db { fn send(&self) {} }
        impl Db { fn other(&self) {} } impl Drop for Db { fn drop(&mut self) {} }
        macro_rules! mail { ($ty:ident) => { impl Mail for $ty { fn send(&self) {} } } }
        pub struct Web; mail!(Web);";
    let ask = |cx: &ProjectCx| {
        let functions = cx.functions().into_iter();
        let with_docs = functions.filter_map(|function| {
            let docs = function.in_trait()?.docs();
            Some(format!(
                "{} {}",
                function.full_names().join(", "),
                docs.trim()
            ))
        });
        with_docs.collect()
    };
    let expected = ["my_app::Db::send Sends it.", "my_app::Web::send Sends it."];
    assert_eq!(answers(code, ask), expected);
}

/// So "no way out" does not say that a method is fine.
#[test]
fn a_sure_target_can_have_no_body() {
    let code = |body: &str| {
        format!(
            "pub trait Mail {{ fn send(&self){body} }} pub fn all(mail: &dyn Mail) {{ mail.send(); }}"
        )
    };
    for (body, expected) in [(";", "false 0"), (" { go() }", "true 1")] {
        let ask = |cx: &ProjectCx| {
            let target = cx.method_calls("send")[0].sure_targets()[0];
            let exits = target.exits_without(|_| false).len();
            vec![format!("{} {exits}", target.body().is_some())]
        };
        assert_eq!(answers(&code(body), ask), [expected], "{body}");
    }
}
