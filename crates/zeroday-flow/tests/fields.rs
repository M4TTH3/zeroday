//! Parts of a value: the fields of structs and the places in tuples.

mod support;

use support::{all_are_found, none_are_found, work_time};

const TYPES: &str = "
    struct P { name: String, sort: String }
    struct User { name: String, id: String }
    struct Team { lead: User, title: String }
    struct Pair(String, String);
    struct Only(String);
    enum Way { Two(String, String), Named { name: String, id: String }, None }
    struct Guard { user: User }
    struct Session { user: User, id: u32 }
    impl std::ops::Deref for Session { type Target = User; fn deref(&self) -> &User { &self.user } }
    impl Session { fn number(&self) -> u32 { sqlx::query(&self.id); 1 } }
    union Same { text: Name, bytes: Name }
    fn search(user: &User) { sqlx::query(&user.id); }
    impl std::ops::Deref for Guard { type Target = User; fn deref(&self) -> &User { &self.user } }
    impl User {
        fn new(name: String, id: String) -> User { User { name, id } }
        fn rename(&mut self, to: String) { self.name = to; }
        fn name(&self) -> &str { &self.name }
        fn id(&self) -> &str { &self.id }
        fn with_id(mut self, id: String) -> Self { self.id = id; self }
        fn search(&self) { sqlx::query(&self.id); }
    }
    fn split(a: String, b: String) -> (String, String) { (a, b) }
    fn swap(pair: (String, String)) -> (String, String) { (pair.1, pair.0) }
    fn fill(user: &mut User, with: String) { user.id = with; }
";

fn with_types(bodies: &[&str]) -> Vec<String> {
    let codes = bodies.iter().map(|body| format!("{TYPES} f {{ {body} }}"));
    codes.collect()
}

#[track_caller]
fn found(bodies: &[&str]) {
    let codes = with_types(bodies);
    all_are_found(&codes.iter().map(String::as_str).collect::<Vec<_>>());
}

#[track_caller]
fn not_found(bodies: &[&str]) {
    let codes = with_types(bodies);
    none_are_found(&codes.iter().map(String::as_str).collect::<Vec<_>>());
}

#[test]
fn another_field_is_not_untrusted() {
    not_found(&[
        "let u = User { name: p.name, id: x() }; sqlx::query(&u.id);",
        "let User { id, .. } = User { name: p.name, id: x() }; sqlx::query(&id);",
        "let mut u = User { name: x(), id: x() }; u.name = p.name; sqlx::query(&u.id);",
        "let t = Team { lead: User { name: p.name, id: x() }, title: x() }; sqlx::query(&t.lead.id);",
        "let t = Team { lead: User { name: p.name, id: x() }, title: x() }; sqlx::query(&t.title);",
        "let u = User { name: p.name, id: x() }; let u = u.clone(); sqlx::query(&u.id);",
        "let u = Some(User { name: p.name, id: x() }); if let Some(u) = u { sqlx::query(&u.id); }",
        "let u = Arc::new(Mutex::new(User { name: p.name, id: x() })); sqlx::query(&u.lock().unwrap().id);",
        "let (a, b) = (p.name, x()); sqlx::query(&b);",
        "let pair = (p.name, x()); sqlx::query(&pair.1);",
        "let (mut a, mut b) = (x(), x()); (a, b) = (p.name, x()); sqlx::query(&b);",
        "let Pair(a, b) = Pair(p.name, x()); sqlx::query(&b);",
        "let w = Way::Two(p.name, x()); if let Way::Two(a, b) = w { sqlx::query(&b); }",
        "let w = Way::Named { name: p.name, id: x() }; if let Way::Named { id, .. } = w { sqlx::query(&id); }",
        "let all = vec![User { name: p.name, id: x() }]; for u in &all { sqlx::query(&u.id); }",
        "let all = vec![(p.name, x())]; for (a, b) in all { sqlx::query(&b); }",
        "let all = vec![(p.name, x())]; all.iter().for_each(|(a, b)| { sqlx::query(b); });",
    ]);
}

/// A value is only one case of an enum at a time.
#[test]
fn another_case_is_not_untrusted() {
    let all = "enum Page { Text(String), Raw(String), Sent { to: String }, Kept { to: String, id: String } }
        impl Page {
            fn of(name: String) -> Result<Page, E> { if name.is_empty() { return Ok(Self::Text(name)); } Ok(Self::Raw(x())) }
            fn go(&self) { match self { Page::Raw(q) => { sqlx::query(q); } _ => {} } }
        }";
    let with = |body: &str| format!("{all} use Page::Raw; f {{ {body} }}");
    for body in [
        "if let Page::Raw(q) = Page::Text(p.name) { sqlx::query(&q); }",
        "if let Raw(q) = Page::Text(p.name) { sqlx::query(&q); }",
        "if let Page::Raw(q) = Page::of(p.name)? { sqlx::query(&q); }",
        "Page::Text(p.name).go();",
        "Page::Sent { to: p.name }.go();",
        "if let Page::Kept { to, .. } = (Page::Sent { to: p.name }) { sqlx::query(&to); }",
        "if let Page::Kept { id, .. } = (Page::Kept { to: p.name, id: x() }) { sqlx::query(&id); }",
        "let all = vec![Page::Text(p.name)]; for one in all { one.go(); }",
    ] {
        none_are_found(&[&with(body)]);
    }
    for body in [
        "if let Page::Raw(q) = Page::Raw(p.name) { sqlx::query(&q); }",
        "if let Raw(q) = Page::Raw(p.name) { sqlx::query(&q); }",
        "if let Page::Raw(q) = Raw(p.name) { sqlx::query(&q); }",
        "if let Page::Text(q) = Page::of(p.name)? { sqlx::query(&q); }",
        "Page::Raw(p.name).go();",
        "if let Page::Kept { to: q, .. } = (Page::Kept { to: p.name, id: x() }) { sqlx::query(&q); }",
        "match Page::Raw(p.name) { Page::Text(q) | Page::Raw(q) => { sqlx::query(&q); } _ => {} }",
        // Anything can be in there.
        "let page: Page = serde_json::from_str(&p.name)?; page.go();",
        "let page: Page = p.name.into(); page.go();",
        "let page = Some(p.name).map(Page::Raw)?; page.go();",
    ] {
        all_are_found(&[&with(body)]);
    }
    // A macro made one of them, or it has another name.
    all_are_found(&[
        "make! { enum Way { One(S) } } f { if let Way::One(q) = Way::One(p.name) { sqlx::query(&q); } }",
        "enum Way { One(S), Two(S) } type Road = Way;
            f { if let Way::One(q) = Road::One(p.name) { sqlx::query(&q); } }",
    ]);
}

#[test]
fn the_same_field_is_untrusted() {
    found(&[
        "let u = User { name: p.name, id: x() }; sqlx::query(&u.name);",
        "let u = User { name: p.name, id: x() }; sqlx::query(&u);",
        "let User { name, .. } = User { name: p.name, id: x() }; sqlx::query(&name);",
        "let User { name: other, .. } = User { name: p.name, id: x() }; sqlx::query(&other);",
        "let mut u = User { name: x(), id: x() }; u.name = p.name; sqlx::query(&u.name);",
        "let mut u = User { name: x(), id: x() }; u.name.push_str(&p.name); sqlx::query(&u.name);",
        "let mut u = User { name: x(), id: x() }; u.name += &p.name; sqlx::query(&u.name);",
        "let mut u = User { name: x(), id: x() }; write!(u.name, \"{}\", p.name); sqlx::query(&u.name);",
        "let t = Team { lead: User { name: p.name, id: x() }, title: x() }; sqlx::query(&t.lead.name);",
        "let t = Team { lead: User { name: p.name, id: x() }, title: x() }; let l = t.lead; sqlx::query(&l.name);",
        "let mut t = old(); t.lead.name = p.name; let l = &t.lead; sqlx::query(&l.name);",
        "let mut t = old(); t.lead = User { name: p.name, id: x() }; sqlx::query(&t.lead.name);",
        "let u = User { id: x(), ..User { name: p.name, id: x() } }; sqlx::query(&u.name);",
        "let (a, b) = (x(), p.name); sqlx::query(&b);",
        "let pair = (x(), p.name); sqlx::query(&pair.1);",
        "let (.., b) = (x(), x(), p.name); sqlx::query(&b);",
        "let (a, .., b) = (x(), x(), p.name); sqlx::query(&b);",
        "let ((a, b), c) = ((x(), p.name), x()); sqlx::query(&b);",
        "let [a, b] = [x(), p.name]; sqlx::query(&b);",
        "let list = [x(), p.name]; sqlx::query(&list[1]);",
        "let (mut a, mut b) = (x(), x()); (a, b) = (x(), p.name); sqlx::query(&b);",
        "let Pair(a, b) = Pair(x(), p.name); sqlx::query(&b);",
        "let pair = Pair(x(), p.name); sqlx::query(&pair.1);",
        "let Only(a) = Only(p.name); sqlx::query(&a);",
        "let only = Only(p.name); sqlx::query(&only.0);",
        "let w = Way::Two(x(), p.name); if let Way::Two(a, b) = w { sqlx::query(&b); }",
        "let w = Way::Named { name: p.name, id: x() }; if let Way::Named { name, .. } = w { sqlx::query(&name); }",
        "let all = vec![(x(), p.name)]; for (a, b) in all { sqlx::query(&b); }",
        "let all = vec![(x(), p.name)]; all.iter().for_each(|(a, b)| { sqlx::query(b); });",
    ]);
}

#[test]
fn a_reference_to_a_field_writes_to_it() {
    found(&[
        "let mut u = old(); let n = &mut u.name; n.push_str(&p.name); sqlx::query(&u.name);",
        "let mut u = old(); let n = &mut u.name; *n = p.name; sqlx::query(&u.name);",
        "let mut u = old(); let r = &mut u; r.name = p.name; sqlx::query(&u.name);",
        "let mut u = old(); let User { name, .. } = &mut u; *name = p.name; sqlx::query(&u.name);",
        "let mut u = old(); let (a, b) = (&mut u.name, x()); a.push_str(&p.name); sqlx::query(&u.name);",
        "let mut u = old(); let r = &mut u; let n = &mut r.name; *n = p.name; sqlx::query(&u.name);",
        "let mut t = old(); let l = &mut t.lead; l.name = p.name; sqlx::query(&t.lead.name);",
        "let mut u = old(); std::mem::swap(&mut u.name, &mut p.name); sqlx::query(&u.name);",
    ]);
    not_found(&[
        "let mut u = User { name: x(), id: x() }; let n = &mut u.name; n.push_str(&p.name); sqlx::query(&u.id);",
        "let mut u = User { name: x(), id: x() }; let r = &mut u; r.name = p.name; sqlx::query(&u.id);",
    ]);
}

#[test]
fn functions_know_which_part_they_change() {
    found(&[
        "let u = User::new(p.name, x()); sqlx::query(&u.name);",
        "let u = User::new(p.name, x()); sqlx::query(u.name());",
        "let mut u = User::new(x(), x()); u.rename(p.name); sqlx::query(&u.name);",
        "let mut u = User::new(x(), x()); u.rename(p.name); sqlx::query(u.name());",
        "let u = User::new(x(), x()).with_id(p.name); sqlx::query(&u.id);",
        "let u = User::new(x(), x()).with_id(p.name); u.search();",
        "let mut u = User::new(x(), x()); fill(&mut u, p.name); sqlx::query(&u.id);",
        "let (a, b) = split(x(), p.name); sqlx::query(&b);",
        "let (a, b) = swap((x(), p.name)); sqlx::query(&a);",
        "let (a, b) = swap(split(p.name, x())); sqlx::query(&b);",
    ]);
    not_found(&[
        "let u = User::new(p.name, x()); sqlx::query(&u.id);",
        "let u = User::new(p.name, x()); sqlx::query(u.id());",
        "let u = User::new(p.name, x()); u.search();",
        "let mut u = User::new(x(), x()); u.rename(p.name); sqlx::query(&u.id);",
        "let u = User::new(x(), x()).with_id(p.name); sqlx::query(u.name());",
        "let mut u = User::new(x(), x()); fill(&mut u, p.name); sqlx::query(&u.name);",
        "let (a, b) = split(p.name, x()); sqlx::query(&b);",
        "let (a, b) = swap((x(), p.name)); sqlx::query(&b);",
    ]);
}

/// If the value is not what it looks like, all of it counts.
#[test]
fn an_unknown_form_takes_all_parts() {
    found(&[
        // `Deref` leads to the user in the guard.
        "let g = Guard { user: User { name: p.name, id: x() } }; sqlx::query(&g.name);",
        "let mut g = old_guard(); g.name = p.name; sqlx::query(&g.user.name);",
        // A map has pairs, and gives their second part.
        "let m: HashMap<_, _> = [(x(), p.name)].into_iter().collect(); sqlx::query(&m[\"a\"]);",
        "let m: HashMap<_, _> = [(x(), p.name)].into_iter().collect(); sqlx::query(m.get(\"a\").unwrap());",
        "let m: HashMap<_, _> = [(x(), p.name)].into_iter().collect(); for v in m.values() { sqlx::query(v); }",
        // These put pairs around the values, or take them apart.
        "for (n, u) in vec![p.name].iter().enumerate() { sqlx::query(u); }",
        "for (a, b) in one.iter().zip(vec![p.name]) { sqlx::query(b); }",
        "let (a, b): (Vec<_>, Vec<_>) = vec![(x(), p.name)].into_iter().unzip(); sqlx::query(&b[0]);",
        "let (a, b) = p.name.split_once(',').unwrap(); sqlx::query(b);",
        // Something of others can do anything.
        "let u = other::change(User { name: p.name, id: x() }); sqlx::query(&u.id);",
        "let u: Other = User { name: p.name, id: x() }.into(); sqlx::query(&u.id);",
        "let s = serde_json::to_string(&User { name: p.name, id: x() }).unwrap(); sqlx::query(&s);",
        "let s = format!(\"{:?}\", User { name: p.name, id: x() }); sqlx::query(&s);",
        // This is a C function and not a struct with two parts.
        "let mut v = vec![0; 3]; crate::win::RegQueryValue(&p.name, &mut v); sqlx::query(&v);",
        // Deeper than we go.
        "let mut a = old(); a.b.c.d.e = p.name; sqlx::query(&a.b.c.d.e);",
        "let mut a = old(); a.b.c.d.e = p.name; let c = a.b.c; sqlx::query(&c.d.e);",
    ]);
}

#[test]
fn a_new_value_replaces_the_old_one() {
    not_found(&[
        "let mut u = User { name: p.name, id: x() }; u = User { name: x(), id: x() }; sqlx::query(&u.name);",
        "let mut pair = (p.name, x()); pair = (x(), x()); sqlx::query(&pair.0);",
    ]);
}

/// Both the `Session` and the `User` in it have an `id`.
#[test]
fn a_type_inside_can_have_the_same_fields() {
    found(&[
        "let s = Session { user: User { name: x(), id: p.id }, id: 1 }; s.search();",
        "let s = Session { user: User { name: x(), id: p.id }, id: 1 }; search(&s);",
        "let s = Session { user: User { name: x(), id: p.id }, id: 1 }; let u: &User = &s; sqlx::query(&u.id);",
        "let s = Session { user: p, id: x() }; sqlx::query(&(*s).id);",
    ]);
    not_found(&[
        "let s = Session { user: p, id: 1 }; s.number();",
        "let s = Session { user: p, id: 1 }; sqlx::query(&s.id);",
    ]);
}

/// `id` is also in a type without a `name`, so only the type tells them apart.
#[test]
fn a_default_has_the_fields_of_its_type() {
    let code = |body: &str| {
        format!(
            "#[derive(Default)] struct Page {{ name: String, id: String }}
            struct Row {{ id: String, size: u8 }} f {{ {body} }}"
        )
    };
    let read_other = "let mut a = Page::default(); a.id = p.name; sqlx::query(&a.name);";
    let read_same = "let mut a = Page::default(); a.id = p.name; sqlx::query(&a.id);";
    none_are_found(&[&code(read_other)]);
    all_are_found(&[&code(read_same)]);
}

#[test]
fn fields_of_a_union_are_the_same_place() {
    let body = "let mut s = Same { text: x() }; s.text = p.name; sqlx::query(&s.bytes);";
    found(&[body]);
    let with_note = TYPES.replace("union Same", "union /* a note */ Same");
    all_are_found(&[&format!("{with_note} f {{ {body} }}")]);
    let no_union = TYPES.replace("union Same", "struct /* a union */ Same");
    none_are_found(&[&format!("{no_union} f {{ {body} }}")]);
}

/// A macro can write the `Deref`, or it has another name in this file.
#[test]
fn a_type_can_change_in_many_ways() {
    let types =
        "struct User { name: String, id: String } struct Guard { user: User, name: String }";
    let read = "let g = Guard { user: User { name: p.name, id: x() }, name: x() }; for a in &g { sqlx::query(&a.name); }";
    let code = |before: &str| format!("{types} {before} f {{ {read} }}");
    none_are_found(&[&code("")]);
    let next = "type Item = User; fn into_iter(self) -> I { y(self) }";
    all_are_found(&[
        &code(&format!("impl IntoIterator for &Guard {{ {next} }}")),
        &code(&format!(
            "use std::iter::IntoIterator as I; impl I for Guard {{ {next} }}"
        )),
        &code(&format!(
            "macro_rules! all {{ ($t:ty) => {{ impl IntoIterator for &$t {{ {next} }} }} }} all!(Guard);"
        )),
    ]);
    // The macro is only about the types that it gets.
    none_are_found(&[&code(&format!(
        "struct Other; macro_rules! all {{ ($t:ty) => {{ impl IntoIterator for &$t {{ {next} }} }} }} all!(Other);"
    ))]);
}

/// A future gives what is in it, and these only run it.
#[test]
fn a_future_keeps_the_fields() {
    let user = "User { name: p.name, id: x() }";
    let ways = [
        "Box::pin(async move { USER }).await",
        "block_on(async move { USER })",
        "handle.block_on(async move { USER })",
        "tokio::spawn(async move { USER }).await.unwrap()",
        "tokio::task::spawn_blocking(move || USER).await.unwrap()",
        "tokio::time::timeout(TEN, async move { USER }).await.unwrap()",
        "async move { USER }.instrument(SPAN).await",
    ];
    for way in ways {
        let way = way.replace("USER", user);
        found(&[&format!("let u = {way}; sqlx::query(&u.name);")]);
        not_found(&[&format!("let u = {way}; sqlx::query(&u.id);")]);
    }
}

/// Only the name is the same, so anything can come out.
#[test]
fn a_function_that_is_only_called_like_that_can_do_more() {
    let user = "User { name: p.name, id: x() }";
    for way in [
        "other::spawn(USER)",
        "timeout(USER)",
        "USER.instrument(SPAN)",
        "USER.boxed()",
    ] {
        let way = way.replace("USER", user);
        found(&[&format!("let u = {way}; sqlx::query(&u.id);")]);
    }
}

/// Then `&guard` can be the value inside, with fields that have the same names.
#[test]
fn a_type_can_stand_for_another_one() {
    let start = "struct P { name: String } struct User { name: String, id: u8 }";
    let deref = "{ type Target = User; fn deref(&self) -> &User { &self.user } }";
    let body = "f { let g = Guard { user: User { name: p.name, id: 1 }, name: x() };
        let u: &User = &g; sqlx::query(&u.name); }";
    let fields = "struct Guard { user: User, name: String }";
    for ways in [
        format!("{fields} impl Deref for Guard {deref}"),
        format!("{fields} type Other = Guard; type More = Other; impl Deref for More {deref}"),
        format!(
            "{fields} macro_rules! m {{ ($t:ident) => {{ impl $t for Guard {deref} }} }} m!(Deref);"
        ),
        format!(
            "{fields} macro_rules! m {{ ($t:ty) => {{ impl Deref for $t {deref} }} }} m!(Guard);"
        ),
        format!("#[derive(Clone, Deref)] {fields}"),
        format!("#[derive(derive_more::AsRef)] {fields}"),
    ] {
        all_are_found(&[&format!("{start} {ways} {body}")]);
    }
    none_are_found(&[&format!("{start} #[derive(Clone)] {fields} {body}")]);
}

/// This was once so slow that it used up all memory.
#[test]
fn a_type_can_have_thousands_of_fields() {
    let fields = |end: &str| {
        let all = (0..20_000).map(|n| format!("f{n}: {end}"));
        all.collect::<Vec<_>>().join(", ")
    };
    let code = format!(
        "struct Big {{ {} }} struct Other {{ f1: T, f2: T }}
         f {{ let mut b: Big = x(); b.f1 = p.name; b.f3 = x(); sqlx::query(&b.f1); }}",
        fields("T")
    );
    all_are_found(&[&code]);
    let code = code.replace("query(&b.f1)", "query(&b.f3)");
    support::none_are_found(&[&code]);
}

/// Every part once had the full name of its case, and this took 2 GB.
#[test]
fn a_case_can_have_a_long_name_and_many_parts() {
    let code = |read| {
        let name = "C".repeat(900);
        let parts = "T, ".repeat(50_000);
        format!(
            "enum E {{ {name}({parts}), D(T, T) }}
            f {{ let e = E::D(p.name, x()); if let E::D(a, b) = e {{ sqlx::query(&{read}); }} }}"
        )
    };
    all_are_found(&[&code("a")]);
    none_are_found(&[&code("b")]);
}

/// Each leaves out another field, so no two have the same ones in common.
#[test]
fn many_types_can_have_almost_the_same_fields() {
    let types = (0..250).map(|left_out| {
        let fields = (0..250).filter(|&n| n != left_out);
        let fields: Vec<String> = fields.map(|n| format!("f{n}: T")).collect();
        format!("struct S{left_out} {{ {} }}", fields.join(", "))
    });
    let types: String = types.collect();
    let code = |read| {
        format!("{types} f {{ let s = S9 {{ f1: p.name, f2: x() }}; sqlx::query(&s.{read}); }}")
    };
    let time = work_time(|| {
        all_are_found(&[&code("f1")]);
        none_are_found(&[&code("f2")]);
        // Without the type, these two are only apart if no type turns into another one.
        let unknown = "f { let mut s = load(); s.f1 = p.name; sqlx::query(&s.f2); }";
        let turns = "impl std::ops::Deref for S1 {} impl std::ops::Deref for S2 {}";
        none_are_found(&[&format!("{types} {unknown}")]);
        all_are_found(&[&format!("{types} {turns} {unknown}")]);
    });
    // Without a limit, this takes many minutes.
    assert!(time.as_secs() < 90, "{time:?}");
}

/// What a list already has does not get into the next thing that is added.
#[test]
fn adding_to_a_list_changes_only_the_list() {
    let code = |sink: &str| {
        format!(
            "struct Repo {{ all: Vec<String>, next: String }}
            f {{ let mut r = Repo {{ all: vec![], next: x() }}; r.all.push(p.name);
                loop {{ sqlx::query(&{sink}); r.all.push(r.next.clone()); }} }}"
        )
    };
    none_are_found(&[&code("r.next")]);
    all_are_found(&[&code("r.all")]);
    // This is no channel, and can write its answer into the second one.
    all_are_found(&[
        "f { let out = Arc::new(Mutex::new(String::new())); c.send(&p.name, out.clone()); sqlx::query(&out.lock()?); }",
    ]);
}

/// With too many parts to tell apart, those that have the most in common become one first. So many
/// settings say nothing about the user.
#[test]
fn many_fields_of_one_part_say_nothing_about_the_others() {
    let names = || (0..25).map(|number| format!("f{number}"));
    let types: String = names().map(|name| format!("{name}: String, ")).collect();
    let fill: String = names()
        .map(|name| format!("a.set.{name} = p.{name}; "))
        .collect();
    let code = |shown: &str| {
        format!(
            "struct Set {{ {types} }} struct User {{ name: String, id: String }}
             struct App {{ set: Set, user: User, other: User }}
             f {{ let mut a: App = load(); a.user.name = p.name; a.other.name = p.name; {fill}
                 sqlx::query(&a.{shown}); }}"
        )
    };
    none_are_found(&[&code("user.id"), &code("other.id")]);
    all_are_found(&[&code("user.name"), &code("set.f3"), &code("set.f24")]);
}

#[test]
fn a_new_value_replaces_a_field() {
    none_are_found(&[
        "f { let mut a = p.clone(); a.name = x(); sqlx::query(&a.name); }",
        "f { let mut a = User { name: p.name, id: x() }; a.name = x(); sqlx::query(&a.name); }",
        "f { let mut a = p.clone(); a.one = x(); sqlx::query(&a.one.two); }",
    ]);
    all_are_found(&[
        "f { let mut a = p.clone(); a.other = x(); sqlx::query(&a.name); }",
        "f { let mut a = p.clone(); a.one.two = x(); sqlx::query(&a.one.three); }",
        "f { let mut a = p.clone(); if x() { a.name = x(); } sqlx::query(&a.name); }",
        "f { let mut a = p.clone(); a.name = x(); a = p; sqlx::query(&a.name); }",
        "f { let mut a = p.clone(); a.name = x(); a.name = p.name; sqlx::query(&a.name); }",
        "f { let mut a = p.clone(); a.name = x(); a.name += &p.name; sqlx::query(&a.name); }",
        "f { let mut a = p.clone(); a.name = format!(\"a{}\", a.name); sqlx::query(&a.name); }",
        "f { let mut a = p.clone(); sqlx::query(&a.name); a.name = x(); }",
        // Only one item is new, and nobody knows which one.
        "f { let mut a = p.clone(); a.all[i].name = x(); sqlx::query(&a.all[j].name); }",
    ]);
}

#[test]
fn a_method_can_give_the_place_to_write_to() {
    let code = |read: &str| {
        format!(
            "struct A {{ inner: B }} struct B {{ bad: String, good: String }}
            impl A {{ fn inner_mut(&mut self) -> &mut B {{ &mut self.inner }} }}
            f {{ let mut a = A::default(); *a.inner_mut() = B {{ bad: p.name, good: x() }};
                sqlx::query(&{read}); }}"
        )
    };
    all_are_found(&[&code("a.inner.bad")]);
}

/// A list, a cell or a channel holds the same thing that goes in.
#[test]
fn fields_stay_apart_in_other_things() {
    let ways = [
        "let mut l = Vec::new(); l.push(v); let v = l.pop().unwrap();",
        "let l = vec![v]; let v = l[0].clone();",
        "let l = vec![v]; let v = l[..1][0].clone();",
        "let l = vec![v]; let v = l.get(0).cloned().unwrap();",
        "let mut l: Vec<User> = Vec::new(); l.push(v); let v = l[i].clone();",
        "let mut l = VecDeque::new(); l.push_back(v); let v = l.pop_front().unwrap();",
        "let (tx, rx) = mpsc::channel(); tx.send(v).unwrap(); let v = rx.recv().unwrap();",
        "let c = std::sync::OnceLock::new(); c.set(v).unwrap(); let v = c.get().unwrap();",
        "let c = Mutex::new(v); let v = c.into_inner().unwrap();",
        "let c = std::borrow::Cow::Owned(v); let v = c.into_owned();",
        "let v = (|x| x)(v);",
        "let v = thread::spawn(move || v).join().unwrap();",
    ];
    let code = |way: &str, read: &str| {
        format!(
            "struct User {{ name: String, id: String }}
            f {{ let v = User {{ name: p.name, id: x() }}; {way} sqlx::query(&v.{read}); }}"
        )
    };
    for way in ways {
        all_are_found(&[&code(way, "name")]);
        none_are_found(&[&code(way, "id")]);
    }
}

/// `get` of a map gives the second half of a pair, so its fields are not those of the pair.
#[test]
fn nothing_gets_lost_in_a_map() {
    let start = "f { let mut m = HashMap::new();";
    let codes = [
        "m.insert(0, (p.name, x())); sqlx::query(&m[&0].0);",
        "m.insert(0, (p.name, x())); sqlx::query(&m.get(&0).unwrap().0);",
        "m.insert(0, (p.name, x())); sqlx::query(&m.remove(&0).unwrap().0);",
        "m.insert(0, (p.name, x())); for (_, v) in m { sqlx::query(&v.0); }",
        "m.insert(p.name, x()); for (k, _) in m { sqlx::query(&k); }",
        "m.insert(0, (x(), p.name)); for (_, v) in m { sqlx::query(&v.1); }",
    ];
    let codes = codes.map(|code| format!("{start} {code} }}"));
    all_are_found(&codes.each_ref().map(String::as_str));
}

/// Your own list has its items in one of its fields.
#[test]
fn collect_can_make_your_own_type() {
    let own = "struct Rows { all: Vec<P> }
        impl FromIterator<P> for Rows {
            fn from_iter<I: IntoIterator<Item = P>>(i: I) -> Self { Rows { all: i.into_iter().collect() } }
        }";
    all_are_found(&[
        &format!(
            "{own} f {{ let r: Rows = vec![p].into_iter().collect(); sqlx::query(&r.all[0].name); }}"
        ),
        &format!(
            "{own} f {{ let r = vec![p].into_iter().collect::<Rows>(); sqlx::query(&r.all[0].name); }}"
        ),
    ]);
}

/// The type says that a field is a number, also where nobody knows the type any more.
#[test]
fn a_number_from_a_visitor_stays_a_number() {
    let code = |read: &str| {
        format!(
            "struct Page {{ name: String, number: u32 }}
            fn f(Query(p): Query<Page>) {{ let p = Some(p).unwrap(); sqlx::query({read}); }}"
        )
    };
    none_are_found(&[&code("&format!(\"{}\", p.number)")]);
    all_are_found(&[&code("&format!(\"{}\", p.name)")]);
}

/// What is written into one item says nothing about the others.
#[test]
fn a_field_of_one_item_is_not_that_of_all() {
    all_are_found(&[
        "f { let mut v = p.rows; v[0].name = x(); sqlx::query(&v[1].name); }",
        "f { let mut v = p.rows; v[i].name = x(); sqlx::query(&v[j].name); }",
        "f { let mut v = p.rows; v[0].name = x(); sqlx::query(&v[0].other); }",
        "f { let mut v = p.rows; v.get_mut(0).unwrap().name = x(); sqlx::query(&v[1].name); }",
        "f { let mut v = p.rows; v.first_mut().unwrap().name = x(); sqlx::query(&v[1].name); }",
        "f { let mut v = p.rows; for row in &mut v { if a { row.name = x(); } } sqlx::query(&v[1].name); }",
        "f { let mut v = p.rows; let row = &mut v[0]; row.name = x(); sqlx::query(&v[1].name); }",
        "f { let mut a = p.a; let b = &mut a; if c { b.name = x(); } sqlx::query(&a.name); }",
        "struct R { name: S } f { let mut v = vec![R { name: p.name }, x()]; v[1].name = x(); sqlx::query(&v[0].name); }",
        "struct R { name: S } f { let mut v = vec![R { name: p.name }, x()]; let r = &mut v[1]; r.name = x(); sqlx::query(&v[0].name); }",
        "f { let mut a = p.a; let mut b = p.b; let r = if c { &mut a } else { &mut b }; r.name = x(); sqlx::query(&a.name); }",
    ]);
}

/// `format!("{user:?}")` runs your own `impl Debug`, and that can leave out a field.
#[test]
fn a_text_has_what_its_impl_reads() {
    let shown = |interface: &str, body: &str, text: &str| {
        format!(
            "struct Hit {{ name: String, id: String }}
            impl fmt::{interface} for Hit {{ fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{ {body} }} }}
            impl Hit {{ fn all(&self) -> &str {{ &self.name }} }}
            f {{ let hit = Hit {{ name: p.name, id: x() }}; let list = vec![Some(&hit)]; sqlx::query(&{text}); }}"
        )
    };
    let id = r#"write!(f, "Hit({})", self.id)"#;
    let debug = r#"format!("{hit:?}")"#;
    let hidden = [
        shown("Debug", id, debug),
        shown("Debug", id, r#"format!("{:#?}", &hit)"#),
        shown("Debug", id, r#"format!("{list:?}")"#),
        shown(
            "Debug",
            r#"f.debug_struct("Hit").field("id", &self.id).finish_non_exhaustive()"#,
            debug,
        ),
        shown(
            "Debug",
            r#"let Hit { id, .. } = self; write!(f, "{id}")"#,
            debug,
        ),
        shown(
            "Debug",
            r#"let Self { id, name: _ } = self; write!(f, "{id}")"#,
            debug,
        ),
        shown("Debug", r#"f.write_str("Hit")"#, debug),
        shown("Display", id, r#"format!("{hit}")"#),
        shown("Display", id, "hit.to_string()"),
        shown("Display", id, r#"format!("{hit:>8}")"#),
        shown("Display", id, r#"format!("{hit:?>8}")"#),
        shown("Display", id, r#"format!("{hit:x$}")"#),
        shown("Debug", id, r#"format!("{hit:x?}")"#),
        shown("LowerHex", id, r#"format!("{hit:x}")"#),
        shown("UpperHex", id, r#"format!("{hit:#010X}")"#),
    ];
    none_are_found(&hidden.each_ref().map(String::as_str));
    let visible = [
        shown("Debug", &id.replace("id", "name"), debug),
        shown(
            "Debug",
            r#"let Self { id: _, name } = self; write!(f, "{name}")"#,
            debug,
        ),
        // This can show anything.
        shown("Debug", r#"write!(f, "{}", self.all())"#, debug),
        shown("Debug", "show(self, f)", debug),
        // It is another trait, or another way to use the value.
        shown("Display", id, debug),
        shown("Display", id, r#"format!("{hit:x}")"#),
        shown("Display", id, r#"format!("{hit:>8b}")"#),
        shown("LowerHex", id, r#"format!("{hit}")"#),
        shown("LowerHex", id, r#"format!("{hit:X}")"#),
        // Rust calls the one of the type itself.
        shown("Display", id, "hit.to_string()").replace("fn all(", "fn to_string("),
        shown("Display", id, "Arc::new(hit).to_string()").replace("fn all(", "fn to_string("),
        shown("Debug", id, r#"format!("{}", hit.name)"#),
        shown("Debug", id, r#"format!("{hit:?} {}", hit.name)"#),
    ];
    all_are_found(&visible.each_ref().map(String::as_str));
}

/// The pattern takes `guard.user` apart, and not `guard`.
#[test]
fn a_pattern_with_a_type_that_another_one_stands_for() {
    let start = "struct P { name: String } struct User { name: String, id: u8 }
        struct Guard { user: User, name: String }
        impl Deref for Guard { type Target = User; fn deref(&self) -> &User { &self.user } }";
    let guard = "let g = Guard { user: User { name: p.name, id: 1 }, name: x() };";
    for body in [
        "let User { name, .. }: &User = &g; sqlx::query(name);",
        "let User { name: other, .. }: &User = &g; sqlx::query(other);",
        "let u @ User { name, .. }: &User = &g; sqlx::query(name);",
        "let u: &User = &g; let User { name, .. } = u; sqlx::query(name);",
    ] {
        all_are_found(&[&format!("{start} f {{ {guard} {body} }}")]);
    }
}

/// What a request gets through its methods is in it.
#[test]
fn a_value_goes_in_through_a_method() {
    all_are_found(&[
        "f { let mut r = Request::new(body()); *r.uri_mut() = p.name.parse()?; sqlx::query(r); }",
        "f { let mut r = Request::new(body()); *r.url_mut() = p.name; sqlx::query(r); }",
    ]);
}

/// For `(StatusCode::OK, page)`, the answer is the `page`.
#[test]
fn an_answer_is_the_last_part_of_a_tuple() {
    all_are_found(&["f { sqlx::query((StatusCode::OK, p.name).into_response()); }"]);
    none_are_found(&["f { sqlx::query((p.name, x()).into_response()); }"]);
}
