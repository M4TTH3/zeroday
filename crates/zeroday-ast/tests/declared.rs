//! Checks how a call and a method lead to what a trait only promises.

mod support;

use support::{last_call, project};
use zeroday_ast::{Certainty, Kind, Place, Project};

/// Every function that a call names without saying whose code runs, with its line.
fn declarations(code: &str, name: &str) -> Vec<String> {
    let project = project(&[("src/lib.rs", code)]);
    let call = last_call(&project, name);
    let (found, certainty) = project.calls().declarations(&project, call);
    let how = match certainty {
        Certainty::Sure => "sure",
        Certainty::OneOfFew => "one of",
        Certainty::SameName => "maybe",
    };
    let found = found.iter();
    found
        .map(|&at| format!("{how} {}", name_of(&project, at)))
        .collect()
}

fn name_of(project: &Project, at: Place) -> String {
    let names = project.full_names(at).join(" or ");
    names.replace("crate::", "")
}

#[test]
fn a_call_through_a_trait_names_the_method_in_it() {
    let mail = "trait Mail { fn send(&self); fn all(&self) { self.send() } fn make() -> Self; }";
    for (code, name, expected) in [
        (
            "fn f(mail: &dyn Mail) { mail.send(); }",
            "send",
            &["sure Mail::send"][..],
        ),
        (
            "fn f(mail: Box<dyn Mail>) { mail.send(); }",
            "send",
            &["sure Mail::send"],
        ),
        (
            "fn f(mail: impl Mail) { mail.send(); }",
            "send",
            &["sure Mail::send"],
        ),
        (
            "fn f<M: Mail>(mail: M) { mail.send(); }",
            "send",
            &["sure Mail::send"],
        ),
        (
            "fn f(mail: &dyn Mail) { Mail::send(mail); }",
            "send",
            &["sure Mail::send"],
        ),
        (
            "fn f<M: Mail>(mail: &M) { <M as Mail>::send(mail); }",
            "send",
            &["sure Mail::send"],
        ),
        (
            "fn f(mail: &dyn Mail) { mail.all(); }",
            "all",
            &["sure Mail::all"],
        ),
        // A trait has the methods of those that it needs.
        (
            "trait Fast: Mail {} fn f(mail: &dyn Fast) { mail.send(); }",
            "send",
            &["sure Mail::send"],
        ),
        // It does not matter that some type has one.
        (
            "struct Db; impl Mail for Db { fn send(&self) {} } fn f(mail: &dyn Mail) { mail.send(); }",
            "send",
            &["sure Mail::send"],
        ),
        // This one goes to the code of `Db`.
        (
            "struct Db; impl Mail for Db { fn send(&self) {} } fn f(db: Db) { db.send(); }",
            "send",
            &[],
        ),
        // Nobody wrote down what it is.
        (
            "fn f() { lib::load().send(); }",
            "send",
            &["maybe Mail::send"],
        ),
        ("fn f() { lib::load().send(1); }", "send", &[]),
        ("fn f(mail: Vec<u8>) { mail.send(); }", "send", &[]),
        ("fn f() { send(); }", "send", &[]),
        (
            "extern \"C\" { fn open(at: u8); } fn f() { open(1); }",
            "open",
            &["sure open"],
        ),
    ] {
        let code = format!("{mail} {code}");
        assert_eq!(declarations(&code, name), expected, "{code}");
    }
}

#[test]
fn an_impl_leads_to_the_trait() {
    let files = [
        (
            "src/lib.rs",
            "mod mail; mod db; pub struct Other; impl Other { fn send(&self) {} }
            impl Drop for Other { fn drop(&mut self) {} }",
        ),
        (
            "src/mail.rs",
            "pub trait Mail { const NAME: &str; fn send(&self); fn extra(&self) {} }
            fn send() {}",
        ),
        (
            "src/db.rs",
            "use crate::mail::Mail as Post; struct Db;
            impl Post for Db { const NAME: &str = \"db\"; fn send(&self) {}
                fn extra(&self) { fn send() {} } }",
        ),
    ];
    let project = project(&files);
    let mut found = Vec::new();
    for (id, file) in project.files() {
        for node in file.tree.nodes() {
            let place = Place { file: id, node };
            let kind = file.tree.kind(node);
            let is_item = matches!(
                kind,
                Kind::Function { .. } | Kind::Global { .. } | Kind::TypeAlias { .. }
            );
            if is_item && let Some(at) = project.in_trait(place) {
                let same = file.tree.kind(node).name().map(|name| file.tree.text(name));
                found.push(format!("{} {}", same.unwrap(), name_of(&project, at)));
            }
        }
    }
    found.sort();
    let expected = [
        "NAME mail::Mail::NAME",
        "extra mail::Mail::extra",
        "send mail::Mail::send",
    ];
    assert_eq!(found, expected);
}
