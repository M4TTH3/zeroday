//! Checks that a rule can trust a comparison with the visitor.

use zeroday::check;
use zeroday::sdk::{Code, Findings, Kind, Plugin, ProjectCx, Taint, any_of, call, input_of_type};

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
    let mut wrong = Vec::new();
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
             fn me(user: &User) -> u64 {{ user.id }}
             impl User {{ fn id(&self) -> u64 {{ self.id }} fn become(&mut self, id: u64) {{ self.id = id; }} }}
             fn owner_or(id: Option<u64>, user: &User) -> u64 {{ id.unwrap_or(user.id) }}
             fn pick(id: u64, user: &User) -> u64 {{ if x() {{ return id; }} user.id }}
             fn number(id: Option<u64>) -> u64 {{ id.unwrap_or(0) + 1 }}
             fn twice(id: u64) -> u64 {{ once(id) }}
             fn once(id: u64) -> u64 {{ id }}
             fn lent(user: &mut User) -> &mut User {{ user }}
             fn put(user: impl BorrowMut<User>, id: u64) {{ user.borrow_mut().id = id; }}
             fn renamed(user: &mut User) -> &User {{ user.name = 3; user }}
             fn fill(user: &mut User, id: u64) {{ user.id = id; }}
             fn first(a: u64, b: u64) -> bool {{ a == a }}
             fn who(user: &User, id: u64) -> Result<u64, u64> {{ if x() {{ return Err(id); }} Ok(user.id) }}
             macro_rules! set {{ ($a:expr, $b:expr) => {{ $a = $b }}; ($a:ident => $b:expr) => {{ $a = $b }}; }}
             fn load_user(id: u64) -> User {{ db::load_user(id) }}
             fn owns(invoice: &Invoice, user: &User) -> Result<bool, E> {{ Ok(invoice.owner == user.id) }}
             async fn has(invoice: &Invoice, user: &User) -> Result<bool, E> {{ log(); Ok(invoice.owner == user.id && x()) }}
             fn other(invoice: &Invoice, user: &User) -> Result<bool, E> {{ Ok(invoice.owner != user.id) }}
             fn early(invoice: &Invoice, user: &User) -> Result<bool, E> {{ if x() {{ return Ok(true); }} Ok(invoice.owner == user.id) }}
             async fn show(user: User, id: u64) -> Result<(), E> {{ let invoice = find(id); {body} Ok(()) }}"
        );
        let found = check(InvoiceNeedsOwner).file("src/lib.rs", &code).run();
        if found.len() != count {
            wrong.push(format!("{} and not {count}: {body}", found.len()));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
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
            "if !other(&invoice, &user)? { send(invoice); }",
            "if other(&invoice, &user)? { return Err(E); } send(invoice);",
            "if other(&invoice, &user).unwrap_or(true) { return Err(E); } send(invoice);",
            "if owns(&invoice, &user).unwrap_or(false) { send(invoice); }",
            "if !owns(&invoice, &user).unwrap_or_default() { return Err(E); } send(invoice);",
            "let ok = owns(&invoice, &user)?; if !ok { return Err(E); } send(invoice);",
            "let ok = has(&invoice, &user).await?; if ok { send(invoice); }",
            "let ok = !owns(&invoice, &user)?; if ok { return Err(E); } send(invoice);",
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
            "if has(&invoice, &user).await.is_ok() { send(invoice); }",
            "if owns(&invoice, &user).unwrap_or(true) { send(invoice); }",
            "if owns(&invoice, &user).unwrap_or(x()) { send(invoice); }",
            "if other(&invoice, &user).unwrap_or(false) { return Err(E); } send(invoice);",
            "if !other(&invoice, &user)? { return Err(E); } send(invoice);",
            "if other(&invoice, &find(3))? { return Err(E); } send(invoice);",
            "let ok = owns(&invoice, &user)?; if ok { return Err(E); } send(invoice);",
            "let mut ok = owns(&invoice, &user)?; ok = x(); if !ok { return Err(E); } send(invoice);",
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

/// The visitor can choose the `id`, so a value that can also be that one says nothing.
#[test]
fn nothing_else_can_be_the_value() {
    let with = |value: &str| {
        format!("{value} if invoice.owner != owner {{ return Err(E); }} send(invoice);")
    };
    let all = |values: &[&str]| values.iter().map(|value| with(value)).collect::<Vec<_>>();
    let bad = all(&[
        "let owner = parse(id).unwrap_or(user.id);",
        "let owner = parse(id).unwrap_or_else(|| user.id);",
        "let owner = parse(id).map_or(user.id, |id| id);",
        "let owner = user.parent.or(parse(id)).unwrap();",
        "let owner = owner_or(parse(id), &user);",
        "let owner = pick(id, &user);",
        "let owner = match parse(id) { Some(o) => o, None => user.id };",
        "let owner = if x() { id } else { user.id };",
        "let owner; if x() { owner = id; } else { owner = user.id; }",
        "let mut owner = user.id; if let Some(o) = parse(id) { owner = o; }",
        "let mut owner = user.id; change(&mut owner, id);",
        "let owner = load(user.id, id);",
        "let owner = user.id + id;",
        "let owner = user.id.max(id);",
        "let mut u = user.clone(); u.id = id; let owner = u.id;",
        "let mut u = user.clone(); u.become(id); let owner = u.id;",
        "let (_, owner) = (user.id, id);",
        "let both = Both { a: user.id, b: id }; let owner = both.b;",
    ]);
    finds(1, &bad.iter().map(String::as_str).collect::<Vec<_>>());
    // The same function gets something else each time.
    for (a, b) in [("id", "user.id"), ("user.id", "id")] {
        let bad = all(&[
            &format!("let owner = if x() {{ once({a}) }} else {{ once({b}) }};"),
            &format!("let owner = if x() {{ twice({a}) }} else {{ twice({b}) }};"),
            &format!("let owner = Some(once({a})).unwrap_or(once({b}));"),
        ]);
        finds(1, &bad.iter().map(String::as_str).collect::<Vec<_>>());
    }
    finds(
        1,
        &[
            "if ![user.id, id].contains(&invoice.owner) { return Err(E); } send(invoice);",
            "check(&invoice, parse(id).unwrap_or(user.id))?; send(invoice);",
            "if !same(invoice.owner, pick(id, &user)) { return Err(E); } send(invoice);",
            "let mut user = user; user.id = id; if invoice.owner != user.id { return Err(E); } send(invoice);",
        ],
    );
    let good = all(&[
        "let owner = user.id;",
        "let owner = if x() { twice(user.id) } else { twice(user.parent) };",
        "let owner = &user.id;",
        "let owner = user.id.to_string();",
        "let owner = user.id();",
        "let owner = Some(user.id);",
        "let owner = me(&user);",
        "let owner = Id(user.id);",
        "let owner = Uuid::from(user.id);",
        "let owner = user.id as i64;",
        "let owner = format!(\"{}\", user.id);",
        "let owner = { log(); user.id };",
        "let owner = user.parent.unwrap_or(user.id);",
        "let owner = if x() { user.id } else { user.parent };",
        "let owner = match x() { true => user.id, false => return Err(E) };",
        "let Some(owner) = user.parent else { return Err(E); };",
        "let owner = user.parent.ok_or(E)?;",
        "let User { id: owner, .. } = user;",
        "let (owner, _) = (user.id, id);",
        "let both = Both { a: user.id, b: id }; let owner = both.a;",
        "let mut u = user.clone(); u.seen = id; let owner = u.id;",
        "let owner; if x() { owner = user.id; } else { owner = user.parent; }",
    ]);
    finds(0, &good.iter().map(String::as_str).collect::<Vec<_>>());
    finds(
        0,
        &[
            "if ![user.id, user.parent].contains(&invoice.owner) { return Err(E); } send(invoice);",
            "for group in &user.groups { if *group == invoice.owner { send(invoice); return Ok(()); } }",
        ],
    );
}

/// A function can change what a `&mut` input stands for.
#[test]
fn an_input_that_can_be_changed_is_not_the_visitor_any_more() {
    let checks = "if invoice.owner != user.id { return Err(E); } send(invoice);";
    let with = |change: &str| {
        format!("change(&mut user, id)?; Ok(()) }}
        fn change(user: &mut User, id: u64) -> Result<(), E> {{ let invoice = find(id); {change} {checks}")
    };
    for change in [
        "fill(user, id);",
        "std::mem::swap(user, &mut find_user(id));",
        "user.id = id;",
    ] {
        finds(1, &[&with(change)]);
    }
    for change in [
        "",
        "log(user.id);",
        "me(user);",
        "user.groups = groups(id);",
    ] {
        finds(0, &[&with(change)]);
    }
}

/// Rust does not let anybody change a `user: User`, whatever the names sound like.
#[test]
fn an_input_that_nobody_can_change_stays_the_visitor() {
    let macros = "macro_rules! count { ($c:expr, $id:expr) => { $c += 1; log($id); } }
        macro_rules! with { ($u:ident, $b:block) => { let $u = $u.clone(); $b } }";
    for before in [
        "count!(seen, user.id);",
        "with!(user, { log(1) });",
        "user.read_only();",
    ] {
        let checks = "if invoice.owner == user.id { send(invoice); }";
        finds(0, &[&format!("{macros} {before} {checks}")]);
    }
}

/// Another variable can stand for the same user, and change it.
#[test]
fn a_variable_with_a_reference_can_change_the_visitor() {
    let macros = "macro_rules! set { ($a:expr, $b:expr) => { $a.id = $b; } }";
    let with = |start: &str, change: &str| {
        format!(
            "{macros} let mut user = user; {start} {change} if invoice.owner == u.id {{ send(invoice); }}"
        )
    };
    let same = [
        "let u = &mut user;",
        "let same = &mut user; let u = same;",
        "let Some(u) = user.as_mut() else { return Err(E); };",
        "let u = lent(&mut user);",
        "let u = match user.as_mut() { Some(u) => u, None => return Err(E) };",
        "let u = if x() { &mut user } else { return Err(E) };",
        "let ref mut u = user;",
        "let u = Arc::get_mut(&mut user).unwrap();",
    ];
    for start in same {
        for change in [
            "fill(u, id);",
            "set!(u, id);",
            "u.id = id;",
            "u.become(id);",
            "u.load(id);",
        ] {
            finds(1, &[&with(start, change)]);
        }
    }
    for start in [
        "let u = &user;",
        "let u = &mut user;",
        "let u = user.clone();",
        "let u = renamed(&mut user);",
    ] {
        finds(0, &[&with(start, "log(u.id); me(u); u.id();")]);
    }
    let groups = "let mut user = user; let groups = &mut user.groups; groups.push(id);
        if groups.contains(&invoice.owner) { send(invoice); }";
    let each = "let mut users = vec![user]; for u in users.iter_mut() { u.groups.push(id);
        if u.groups.contains(&invoice.owner) { send(invoice); return Ok(()); } }";
    let matched =
        "let mut user = user; let u = match user.as_mut() { Some(u) => u, None => return Err(E) };
        u.groups.push(id); if u.groups.contains(&invoice.owner) { send(invoice); }";
    let pair = "let mut user = user; let (u, _) = (&mut user, 1); fill(u, id);
        if invoice.owner == u.id { send(invoice); }";
    let given = with("let u = &mut user;", "put(u, id);");
    finds(1, &[groups, each, matched, pair, &given]);
}

/// The user of `session()` is only the visitor if the rule says so.
#[test]
fn a_rule_can_name_more_than_one_visitor() {
    struct Compared(bool);

    impl Plugin for Compared {
        fn id(&self) -> &'static str {
            "compared"
        }

        fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
            let is_input = |code: Code| matches!(code.kind(), Kind::Param { .. });
            let mut visitors = cx.find(|code| is_input(code) && code.has_type("crate::User"));
            if self.0 {
                visitors.extend(cx.calls("crate::session"));
            }
            for comparison in cx.compared_with(any_of(visitors)) {
                out.report(comparison, "asks for the visitor");
            }
        }
    }

    let code = |other: &str| {
        format!(
            "pub struct User {{ id: u64 }}
             fn session() -> User {{ db::session() }}
             fn load(id: u64) -> User {{ db::load(id) }}
             fn is_owner(owner: u64, user: &User) -> bool {{ owner == user.id }}
             fn show(user: User, owner: u64) {{ is_owner(owner, &user); }}
             fn old(owner: u64, id: u64) {{ let user = {other}; is_owner(owner, &user); }}"
        )
    };
    for (with_session, other, count) in [
        (true, "session()", 1),
        (false, "session()", 0),
        (true, "load(id)", 0),
    ] {
        let check = check(Compared(with_session)).file("src/lib.rs", &code(other));
        check.finds(count);
    }
}

/// An error can have another value in it than what went well.
#[test]
fn what_is_in_an_error_is_not_the_visitor() {
    let with =
        |value: &str| format!("{value} if invoice.owner != me {{ return Err(E); }} send(invoice);");
    let bad = [
        "let me = match who(&user, id) { Ok(me) => me, Err(other) => other };",
        "let me = match who(&user, id) { Ok(me) | Err(me) => me };",
        "let (Ok(me) | Err(me)) = who(&user, id);",
        "let mut me = user.id; if let Err(other) = who(&user, id) { me = other; }",
        "let me = who(&user, id).unwrap_or_else(|other| other);",
        "let me = who(&user, id).or_else(|other| Ok(other)).unwrap();",
        "let me = who(&user, id).map_or_else(|other| other, |me| me);",
        "let me = who(&user, id).unwrap_err();",
        "let me = who(&user, id).err().unwrap();",
        "let me = async { if x() { return id; } user.id }.await;",
    ];
    let good = [
        "let me = who(&user, id)?;",
        "let me = who(&user, id).unwrap();",
        "let Ok(me) = who(&user, id) else { return Err(E); };",
        "let me = match who(&user, id) { Ok(me) => me, Err(_) => return Err(E) };",
        "let me = match who(&user, id) { Ok(me) => me, Err(other) => { log(other); user.id } };",
        "let me = who(&user, id).unwrap_or_else(|_| user.id);",
        "let me = who(&user, id).map_or_else(|_| user.id, |me| me);",
        "let me = match user.parent { Some(me) | Other(me) => me, _ => user.id };",
        "let me = async { if x() { return user.parent; } user.id }.await;",
    ];
    finds(1, &bad.map(with).each_ref().map(String::as_str));
    finds(0, &good.map(with).each_ref().map(String::as_str));
    finds(
        1,
        &[
            "if who(&user, id) == Err(invoice.owner) { send(invoice); }",
            "let owner = invoice.owner; if who(&user, id) == Err(owner) { send(invoice); }",
            "let owner = Err(invoice.owner); if who(&user, id) == owner { send(invoice); }",
            "if who(&user, id).is_err_and(|me| me == invoice.owner) { send(invoice); }",
        ],
    );
}

#[test]
fn a_macro_can_write_into_a_variable() {
    let with =
        |value: &str| format!("{value} if invoice.owner != me {{ return Err(E); }} send(invoice);");
    let bad = [
        "let mut me = user.id; set!(me, id);",
        "let mut me = user.id; set!(me => id);",
        "let me; if x() { me = user.id; } else { set!(me, id); }",
        "let mut me = user.id.to_string(); write!(me, \"{id}\");",
        "let mut u = user.clone(); set!(u.id, id); let me = u.id;",
        "let mut u = user.clone(); fill(&mut u, id); let me = u.id;",
        "let mut u = user.clone(); let same = &mut u; same.id = id; let me = same.id;",
        "let mut u = user.clone(); let same = &mut u; same.id = id; let me = u.id;",
    ];
    let good = [
        "let mut me = user.id; println!(\"{}\", me);",
        "let mut me = user.id; info!(\"{me}\"); assert_eq!(me, 3);",
        "let mut u = user.clone(); set!(u.seen, id); let me = u.id;",
        "let mut me = user.id; let mut count = 0; set!(count, id);",
        "let mut u = user.clone(); let same = &mut u; let me = same.id;",
    ];
    finds(1, &bad.map(with).each_ref().map(String::as_str));
    finds(0, &good.map(with).each_ref().map(String::as_str));
}

/// A `user: &User` in a helper is another one if the caller gives another one.
#[test]
fn a_helper_can_get_another_user() {
    finds(
        1,
        &[
            "let author = load_user(id); if is_owner(&invoice, &author) { send(invoice); }",
            "let author = load_user(id); if owns(&invoice, &author)? { send(invoice); }",
            "let author = load_user(id); if invoice.owner == me(&author) { send(invoice); }",
            "let author = load_user(id); if invoice.owner == author.id() { send(invoice); }",
            "if is_owner(&invoice, &load_user(id)) { send(invoice); }",
            // One caller with another user is enough, because the comparison is for both.
            "is_owner(&invoice, &load_user(id)); if is_owner(&invoice, &user) { send(invoice); }",
        ],
    );
    finds(
        0,
        &[
            "if is_owner(&invoice, &user) { send(invoice); }",
            "if owns(&invoice, &user)? { send(invoice); }",
            "if invoice.owner == me(&user) { send(invoice); }",
            "let me = &user; if is_owner(&invoice, me) { send(invoice); }",
            "let copy = user.clone(); if is_owner(&invoice, &copy) { send(invoice); }",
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
