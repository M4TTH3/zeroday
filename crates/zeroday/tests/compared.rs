//! Checks that a rule can trust a comparison with the visitor.

use zeroday::check;
use zeroday::sdk::{Findings, Plugin, ProjectCx, Taint, any_of, call, input_of_type};

/// Whoever gets an invoice has to be its owner.
struct InvoiceNeedsOwner;

impl Plugin for InvoiceNeedsOwner {
    fn id(&self) -> &'static str {
        "invoice-needs-owner"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let owner_checks = cx.compared_with(input_of_type("User"));
        let taint = Taint::new()
            .source(call("crate::find"))
            .sink(call("crate::send").arg(0))
            .trusted_check_of_part(any_of(owner_checks));
        for way in cx.taint(taint) {
            out.report(way.sink(), "nobody checks the owner")
                .route(&way);
        }
    }
}

#[track_caller]
fn finds(count: usize, bodies: &[&str]) {
    for body in bodies {
        let code = format!(
            "pub struct User {{ pub id: u64, pub groups: Vec<u64> }}
             pub struct Invoice {{ pub owner: u64, pub is_paid: bool }}
             fn find(id: u64) -> Invoice {{ db::load(id) }}
             fn send(invoice: Invoice) {{}}
             fn is_owner(invoice: &Invoice, user: &User) -> bool {{ user.id == invoice.owner }}
             fn check(invoice: &Invoice, id: u64) -> Result<(), E> {{
                 if invoice.owner != id {{ return Err(E); }}
                 Ok(())
             }}
             fn same(a: u64, b: u64) -> bool {{ a == b }}
             fn first(a: u64, b: u64) -> bool {{ a == a }}
             fn owns(invoice: &Invoice, user: &User) -> Result<bool, E> {{ Ok(invoice.owner == user.id) }}
             async fn has(invoice: &Invoice, user: &User) -> Result<bool, E> {{ log(); Ok(invoice.owner == user.id && x()) }}
             fn other(invoice: &Invoice, user: &User) -> Result<bool, E> {{ Ok(invoice.owner != user.id) }}
             fn early(invoice: &Invoice, user: &User) -> Result<bool, E> {{ if x() {{ return Ok(true); }} Ok(invoice.owner == user.id) }}
             async fn show(user: User, id: u64) -> Result<(), E> {{ let invoice = find(id); {body} Ok(()) }}"
        );
        check(InvoiceNeedsOwner)
            .file("src/lib.rs", &code)
            .finds(count);
    }
}

#[test]
fn a_comparison_with_the_visitor_is_a_check() {
    finds(
        0,
        &[
            "if invoice.owner == user.id { send(invoice); }",
            "if invoice.owner != user.id { return Err(E); } send(invoice);",
            "let me = user.id; if me != invoice.owner { return Err(E); } send(invoice);",
            "if &invoice.owner != &user.id { return Err(E); } send(invoice);",
            "if !user.groups.contains(&invoice.owner) { return Err(E); } send(invoice);",
            "if !is_owner(&invoice, &user) { return Err(E); } send(invoice);",
            "check(&invoice, user.id)?; send(invoice);",
            "if invoice.owner.eq(&user.id) { send(invoice); }",
            "if invoice.owner.ne(&user.id) { return Err(E); } send(invoice);",
            "if !invoice.owner.ne(&user.id) { send(invoice); }",
            // The answer of a function is in an `Ok`, or it only gets the numbers.
            "if !owns(&invoice, &user)? { return Err(E); } send(invoice);",
            "if owns(&invoice, &user)? { send(invoice); }",
            "if !has(&invoice, &user).await? { return Err(E); } send(invoice);",
            "if !same(invoice.owner, user.id) { return Err(E); } send(invoice);",
            // The owner is in a variable of its own.
            "let owner = invoice.owner; if owner != user.id { return Err(E); } send(invoice);",
            "let owner = invoice.owner.clone(); if owner != user.id { return Err(E); } send(invoice);",
            "match invoice.owner { id if id == user.id => send(invoice), _ => {} }",
            "let Invoice { owner, .. } = &invoice; if *owner != user.id { return Err(E); } send(invoice);",
            "let Invoice { owner, is_paid } = invoice; if owner != user.id { return Err(E); } send(is_paid);",
            // This stops by itself.
            "assert_eq!(invoice.owner, user.id); send(invoice);",
            "assert_eq!(user.id, invoice.owner, \"not {}\", id); send(invoice);",
        ],
    );
}

#[test]
fn another_comparison_is_none() {
    finds(
        1,
        &[
            "send(invoice);",
            "if invoice.owner == id { send(invoice); }",
            "if invoice.is_paid == true { send(invoice); }",
            "if invoice.owner == user.id { return Err(E); } send(invoice);",
            "if user.id == 0 { return Err(E); } send(invoice);",
            "check(&invoice, id)?; send(invoice);",
            "if invoice.owner.ne(&user.id) { send(invoice); }",
            "if other(&invoice, &user)? { send(invoice); }",
            "if early(&invoice, &user)? { send(invoice); }",
            "if owns(&invoice, &user)? { return Err(E); } send(invoice);",
            "if owns(&invoice, &user).is_ok() { send(invoice); }",
            "owns(&invoice, &user)?; send(invoice);",
            "if let Ok(is_mine) = owns(&invoice, &user) { log(is_mine); send(invoice); }",
            "let is_mine = owns(&invoice, &user)?; send(invoice);",
            "if owns(&invoice, &find(3))? { send(invoice); }",
            "if same(invoice.owner, id) { send(invoice); }",
            "if first(invoice.owner, user.id) { send(invoice); }",
            "if same(user.id, id) { send(invoice); }",
            // The owner is from another one.
            "let owner = invoice.owner; let invoice = find(3); if owner != user.id { return Err(E); } send(invoice);",
            "let mut invoice = invoice; let owner = invoice.owner; invoice = find(3); if owner != user.id { return Err(E); } send(invoice);",
            "let mut owner = invoice.owner; owner = 3; if owner != user.id { return Err(E); } send(invoice);",
            "let mut owner = invoice.owner; owner += 1; if owner != user.id { return Err(E); } send(invoice);",
            "let mut owner = invoice.owner; owner.push(3); if owner != user.id { return Err(E); } send(invoice);",
            "let mut owner = invoice.owner; let same = &mut owner; *same = 3; if owner != user.id { return Err(E); } send(invoice);",
            "let mut owner = 3; if x() { owner = invoice.owner; } if owner != user.id { return Err(E); } send(invoice);",
            "let mut owner = 3; for i in all() { if owner == user.id { send(find(1)); } owner = invoice.owner; }",
            "let mut invoice = invoice; let owner = invoice.owner; reload(&mut invoice); if owner != user.id { return Err(E); } send(invoice);",
            "let order = Order { invoice, id }; let owner = order.id.owner; if owner != user.id { return Err(E); } send(order);",
            "let Invoice { owner, .. } = find(3); if owner != user.id { return Err(E); } send(invoice);",
            "assert_eq!(invoice.owner, id); send(invoice);",
            "assert_ne!(invoice.owner, user.id); send(invoice);",
            "debug_assert_eq!(invoice.owner, user.id); send(invoice);",
            "assert_eq!(user.id, 1, \"{}\", invoice.owner); send(invoice);",
            // The docs say that we do not follow these.
            "let Some(invoice) = Some(invoice).filter(|one| one.owner == user.id) else { return Err(E); }; send(invoice);",
            "let request = Request { invoice }; if !owns(&request.invoice, &user)? { return Err(E); } send(request.invoice);",
            // An admin gets there without the comparison, and only the author of the rule knows
            // whether that is fine.
            "if invoice.owner != user.id && !user.is_admin { return Err(E); } send(invoice);",
            // These say nothing about who has the invoice.
            "if invoice.len() != user.count { return Err(E); } send(invoice);",
            "if invoice.is_paid() != user.has_paid { return Err(E); } send(invoice);",
        ],
    );
}

/// One caller that gives a helper the visitor says nothing about the others.
#[test]
fn every_caller_has_to_give_the_visitor() {
    let start = "struct User { id: u64 } struct Form { id: u64 }
         struct Invoice { owner: u64 }
         impl Invoice { fn is_of(&self, id: u64) -> bool { self.owner == id } }
         fn find(id: u64) -> Invoice { db::load(id) }
         fn send(invoice: Invoice) {}
         fn check(i: &Invoice, id: u64) -> Result<(), E> { if i.owner != id { return Err(E); } Ok(()) }";
    // A helper that nobody calls does not give the visitor either, so it is only there if used.
    let outer = "fn outer(i: &Invoice, id: u64) -> Result<(), E> { check(i, id)?; Ok(()) }";
    let again = "fn again(i: &Invoice, id: u64, n: u8) -> Result<(), E> {
         if n > 0 { again(i, id, n - 1)?; } if i.owner != id { return Err(E); } Ok(()) }";
    let good = [
        ("", "check(&i, user.id)?;"),
        ("", "if !i.is_of(user.id) { return Err(E); }"),
        ("", "let me = user.id; check(&i, me)?;"),
        (outer, "outer(&i, user.id)?;"),
        (again, "again(&i, user.id, 3)?;"),
    ];
    let bad = [
        "check(&i, form.id)?;",
        "if !i.is_of(form.id) { return Err(E); }",
        "check(&i, 1)?;",
        "outer(&i, form.id)?;",
        "again(&i, form.id, 3)?;",
    ];
    let handler = |name: &str, check: &str| {
        format!(
            "fn {name}(user: User, form: Form) -> Result<(), E> {{
                 let i = find(form.id); {check} send(i); Ok(()) }}"
        )
    };
    let count = |code: String| {
        let check = check(InvoiceNeedsOwner).file("src/lib.rs", &format!("{start} {code}"));
        check.run().len()
    };
    let mut wrong = Vec::new();
    let mut has = |wanted: usize, code: String| {
        let found = count(code.clone());
        if found != wanted {
            wrong.push(format!("{found} and not {wanted}: {code}"));
        }
    };
    for ((helper, good), bad) in good.iter().zip(bad) {
        has(0, handler("a", good) + helper);
        has(1, handler("a", bad) + helper);
        has(0, handler("a", good) + &handler("b", good) + helper);
        // One comparison is for both of them, so it counts for none.
        has(2, handler("a", good) + &handler("b", bad) + helper);
    }
    // A call through a trait counts too.
    let guard = |given: &str| {
        format!(
            "trait Guard {{ fn check(&self, i: &Invoice, id: u64) -> Result<(), E>; }}
             struct A; struct B;
             impl Guard for A {{ fn check(&self, i: &Invoice, id: u64) -> Result<(), E> {{
                 if i.owner != id {{ return Err(E); }} Ok(()) }} }}
             impl Guard for B {{ fn check(&self, i: &Invoice, id: u64) -> Result<(), E> {{
                 if i.owner != id {{ return Err(E); }} Ok(()) }} }}
             fn b(g: &dyn Guard, form: Form, user: User, i: Invoice) {{ let _ = g.check(&i, {given}); }}"
        )
    };
    has(
        0,
        handler("a", "A.check(&i, user.id)?;") + &guard("user.id"),
    );
    has(
        1,
        handler("a", "A.check(&i, user.id)?;") + &guard("form.id"),
    );
    // What tests give does not matter.
    let test = "#[cfg(test)] mod tests { #[test] fn t() { check(&i(), 1); } }";
    has(0, handler("a", good[0].1) + test);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn the_visitor_can_come_from_the_server() {
    for (input, count) in [
        ("Extension(user): Extension<User>", 0),
        ("user: Extension<Arc<User>>", 0),
        ("State(user): State<User>", 0),
        ("Extension(user): Extension<Settings>", 1),
    ] {
        let code = format!(
            "struct User {{ id: u64 }}
             fn find(id: u64) -> Invoice {{ db::load(id) }}
             fn send(invoice: Invoice) {{}}
             fn show({input}, id: u64) {{
                 let invoice = find(id); if invoice.owner == user.id {{ send(invoice); }} }}"
        );
        let check = check(InvoiceNeedsOwner).file("src/lib.rs", &code);
        check.finds(count);
    }
}

/// `find` gets the visitor here, but that does not make every field one of the visitor.
#[test]
fn what_was_loaded_for_the_visitor_is_not_the_visitor() {
    let code = "struct User { id: u64 }
         fn find(id: u64) -> Invoice { db::load(id) }
         fn send(invoice: Invoice) {}
         fn show(user: User) { let invoice = find(user.id); if invoice.is_paid == x() { send(invoice); } }";
    check(InvoiceNeedsOwner).file("src/lib.rs", code).finds(1);
}

/// Also if there is no comparison yet, because then the rule reports everything.
#[test]
fn a_wrong_name_is_a_problem() {
    struct Compares(&'static str);

    impl Plugin for Compares {
        fn id(&self) -> &'static str {
            "compares"
        }

        fn check_project(&self, cx: &ProjectCx, _: &mut Findings) {
            cx.compared_with(input_of_type(self.0));
        }
    }

    for body in ["", "user.id == 1;"] {
        let code = format!("pub struct User {{ id: u64 }} fn f(user: User) {{ {body} }}");
        let problems = |name| check(Compares(name)).file("src/lib.rs", &code).problems();
        let wrong = problems("crate::Usre");
        assert_eq!(wrong.len(), 1, "{body}: {wrong:?}");
        assert!(wrong[0].starts_with("source(\"crate::Usre\")"), "{wrong:?}");
        assert!(problems("crate::User").is_empty(), "{body}");
        // Not everyone uses every library.
        assert!(problems("lib::Usre").is_empty(), "{body}");
    }
}
