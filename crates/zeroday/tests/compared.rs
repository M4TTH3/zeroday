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
             fn show(user: User, id: u64) -> Result<(), E> {{ let invoice = find(id); {body} Ok(()) }}"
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
        ],
    );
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
