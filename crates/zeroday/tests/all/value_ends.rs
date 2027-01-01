//! Checks what a rule can find out about what happens to a value in the end.

use crate::support;
use zeroday::sdk::{Code, FileCx, Findings, Kind};

const MORE: &str = "struct Guard { inner: Child } struct Owner { job: Option<Child> }
    impl Guard { fn new(c: Child) -> Self {} fn done(self) {} fn look(&self) {} }
    pub struct Parser { ok: bool }
    impl Parser { fn unwrap(self) -> bool { self.ok } fn is_err(&self) -> bool { true } }
    fn wrap(c: Child) -> Guard {} fn takes(c: Child) {} fn looks(c: &Child) {}
    fn start(c: Child) -> Result<Guard, E> {} async fn connect() -> Result<Child, E> {}
    macro_rules! own { ($x:expr) => { takes($x) } } macro_rules! out { () => { break } }
    macro_rules! next { () => { continue } }";

/// Where the value of the first `a()` ends, without a `z` before that.
fn ends(body: &str) -> String {
    ends_of(body, |cx| cx.find(|code| code.is_call_to("a"))[0])
}

fn ends_of(body: &str, find: impl Fn(FileCx<'_>) -> Code<'_> + Send + Sync + 'static) -> String {
    let rule = move |cx: FileCx, out: &mut Findings| {
        let ends = find(cx).value_ends_without(|code| code.is_call_to("z"));
        let shown = ends.iter().map(|end| {
            let text: String = end
                .code
                .text()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            // For a block, its first line is enough.
            let end_of_line = text.find(';').filter(|_| text.starts_with('{'));
            let short = end_of_line.map_or(&*text, |at| &text[..=at]);
            format!("{:?} {short}", end.kind)
        });
        out.report(find(cx), shown.collect::<Vec<_>>().join(", "));
    };
    let code = format!("{MORE}\nasync fn f(&mut self, x: X, m: M) -> R {body}");
    support::messages(&[("src/lib.rs", &code)], rule).remove(0)
}

fn check_ends(cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        assert_eq!(ends(body), *expected, "{body}");
    }
}

#[test]
fn a_value_can_just_be_dropped() {
    check_ends(&[
        ("{ a(); b(); }", "Dropped a()"),
        ("{ a()?; b(); }", "Dropped a()?"),
        ("{ let _ = a(); b(); }", "Dropped let _ = a();"),
        ("{ _ = a(); b(); }", "Dropped _ = a()"),
        ("{ let n = a().len(); b(); }", "Dropped let n = a().len();"),
        ("{ if a().is_empty() { b(); } }", "Dropped a().is_empty()"),
        ("{ let g = a(); b(); }", "Dropped { let g = a();"),
        (
            "{ b(); { let g = a(); c() }; d(); }",
            "Dropped { let g = a();",
        ),
        (
            "{ let g = a(); b(&g); g.look(); }",
            "Dropped { let g = a();",
        ),
        ("{ let g = a(); drop(g); b(); }", "Dropped drop(g)"),
        (
            "{ let g = a(); std::mem::drop(g); b(); }",
            "Dropped std::mem::drop(g)",
        ),
        (
            "{ let mut g = a(); b(); g = c(); d(g); }",
            "Dropped g = c()",
        ),
        // Each way out by itself.
        (
            "{ let g = a(); if x { return; } takes(g); }",
            "Dropped return, GivenTo takes(g)",
        ),
        (
            "{ let g = a()?; b()?; takes(g); }",
            "Dropped b()?, GivenTo takes(g)",
        ),
        (
            "{ let g = a(); if x { bail!(1); } takes(g); }",
            "Dropped bail!(1), GivenTo takes(g)",
        ),
        (
            "{ let g = a(); if x { takes(g); } }",
            "GivenTo takes(g), Dropped { let g = a();",
        ),
        (
            "{ takes(a(), b()?); }",
            "Dropped b()?, GivenTo takes(a(), b()?)",
        ),
        // A loop has a new one each time.
        ("{ loop { let g = a(); b(); } }", "Dropped { let g = a();"),
        (
            "{ loop { let g = a(); if x { break; } takes(g); } }",
            "Dropped break, GivenTo takes(g)",
        ),
        (
            "{ loop { let g = a(); if x { continue; } takes(g); } }",
            "Dropped continue, GivenTo takes(g)",
        ),
        (
            "{ loop { let g = a(); if x { out!(); } takes(g); } }",
            "Dropped out!(), GivenTo takes(g)",
        ),
        (
            "{ loop { let g = a(); if x { next!(); } takes(g); } }",
            "Dropped next!(), GivenTo takes(g)",
        ),
        (
            "{ for y in x { let g = a(); if y { next!(); } takes(g); } }",
            "Dropped next!(), GivenTo takes(g)",
        ),
        (
            "{ for g in a() { if x { next!(); } takes(g); } }",
            "Dropped next!(), GivenTo takes(g)",
        ),
        (
            "{ let g = a(); for y in x { if y { next!(); } b(y); } takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ 'o: loop { let g = a(); loop { if x { break; } break 'o; } takes(g); } }",
            "Dropped break 'o, GivenTo takes(g)",
        ),
        ("{ for g in a() { b(g); } }", "GivenTo b(g)"),
        (
            "{ let list = a()?; for g in list { b(&g); } }",
            "Dropped { b(&g);",
        ),
        ("{ for _ in a() { b(); } }", "Dropped for _ in a() { b(); }"),
        (
            "{ for g in a().iter() { b(g); } }",
            "Dropped for g in a().iter() { b(g); }",
        ),
        ("{ while let Some(g) = a() { b(&g); } }", "Dropped { b(&g);"),
        (
            "{ while let Some(g) = a() { if x { break; } b(&g); } }",
            "Dropped break, Dropped { if x { break;",
        ),
        (
            "{ let g = a(); loop { if x { return; } } }",
            "Dropped return",
        ),
        ("{ let g = a(); loop { b(); } }", ""),
        // A panic ends everything.
        (
            "{ let g = a(); if x { panic!(); } assert!(y); takes(g); }",
            "GivenTo takes(g)",
        ),
        ("{ let g = a(); std::process::exit(1) }", ""),
        // It is gone at the end of the function, and what comes after that is no matter.
        (
            "{ let g = a(); match x { 1 => b(), 2 => Err(1), _ => return c() } }",
            "Dropped return c(), Dropped { let g = a();",
        ),
        (
            "{ let g = a(); return match x { 1 => b(), _ => Err(1) }; }",
            "Dropped b(), Dropped Err(1)",
        ),
        ("{ a().len() }", "Dropped a().len()"),
        ("{ b(a().len()) }", "Dropped b(a().len())"),
    ]);
}

#[test]
fn somebody_can_get_a_value() {
    check_ends(&[
        ("{ takes(a()); b(); }", "GivenTo takes(a())"),
        ("{ let g = a(); takes(g); b(); }", "GivenTo takes(g)"),
        ("{ let g = a(); x.push(g); b(); }", "GivenTo x.push(g)"),
        (
            "{ let g = a(); x.send(Some(g)).await?; b(); }",
            "GivenTo x.send(Some(g))",
        ),
        (
            "{ std::mem::forget(a()); }",
            "GivenTo std::mem::forget(a())",
        ),
        ("{ let g: Guard = a(); g.done(); b(); }", "GivenTo g.done()"),
        (
            "{ let g = a(); g.commit().await?; b(); }",
            "GivenTo g.commit()",
        ),
        (
            "{ let g = a()?; let out = g.wait_with_output()?; }",
            "GivenTo g.wait_with_output()",
        ),
        ("{ let g = a(); g.join().unwrap(); }", "GivenTo g.join()"),
        ("{ let g = a(); g.join(1); }", "Dropped { let g = a();"),
        ("{ takes(a().into()); }", "GivenTo takes(a().into())"),
        (
            "{ let g: Guard = a().into(); takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = a(); m.push(g.into()); }",
            "GivenTo m.push(g.into())",
        ),
        // A method of your own with the name of one of `Option`.
        (
            "{ let g: Parser = a(); let ok = g.unwrap(); b(ok); }",
            "GivenTo g.unwrap()",
        ),
        (
            "{ let g: Parser = a(); if g.is_err() { return; } takes(g); }",
            "Dropped return, GivenTo takes(g)",
        ),
        // What a closure does with it is its own thing.
        (
            "{ let y = a().map(|g| b(g)); }",
            "GivenTo a().map(|g| b(g))",
        ),
        (
            "{ let g = a(); spawn(async move { g.wait().await; }); }",
            "GivenTo spawn(async move { g.wait().await; })",
        ),
        (
            "{ let g = a(); spawn(move || g.wait()); }",
            "GivenTo spawn(move || g.wait())",
        ),
        (
            "{ let g = a(); let h = move || g.wait(); h(); }",
            "Dropped { let g = a();",
        ),
        (
            "{ let g = a(); let h = || g.wait(); h(); }",
            "Dropped { let g = a();",
        ),
        // Nobody knows what a macro does with it, but these only look.
        ("{ let g = a(); own!(g); }", "GivenTo own!(g)"),
        ("{ let g = a(); lib::track!(g); }", "GivenTo lib::track!(g)"),
        (
            "{ let g = a(); println!(\"{g:?}\"); log::info!(\"{}\", g); }",
            "Dropped { let g = a();",
        ),
        (
            "{ let g = a(); write!(x, \"{g}\"); assert_eq!(g, 1); }",
            "Dropped { let g = a();",
        ),
        (
            "{ let g = a(); tokio::pin!(g); b(); }",
            "Dropped { let g = a();",
        ),
    ]);
}

#[test]
fn a_function_can_return_a_value() {
    check_ends(&[
        ("{ a() }", "Returned a()"),
        ("{ Ok(a()?) }", "Returned Ok(a()?)"),
        (
            "{ let g = a()?; b()?; Ok(g) }",
            "Dropped b()?, Returned Ok(g)",
        ),
        (
            "{ let g = a(); if x { return Some(g); } None }",
            "Returned return Some(g), Dropped { let g = a();",
        ),
        ("{ if x { a() } else { b() } }", "Returned a()"),
        (
            "{ match x { 1 => Ok(Guard { inner: a()? }), _ => b() } }",
            "Returned Ok(Guard { inner: a()? })",
        ),
        (
            "{ let g = a(); match x { 1 => { b(); (g, 1) } _ => c() } }",
            "Returned (g, 1), Dropped { let g = a();",
        ),
        (
            "{ return match x { 1 => a(), _ => b() }; }",
            "Returned return match x { 1 => a(), _ => b() }",
        ),
        (
            "{ loop { if x { break a(); } } }",
            "Returned loop { if x { break a(); } }",
        ),
        ("{ let g = a(); &g }", "Dropped { let g = a();"),
        ("{ let g = a(); g.look() }", "Dropped { let g = a();"),
        // A closure and a block have an end of their own.
        ("{ x.map(|y| a()); }", "Returned a()"),
        (
            "{ let t = async move { let g = a(); b().await; g }; }",
            "Returned g",
        ),
        // It has the value inside.
        ("{ let g = a()?; let y = wrap(g); b(); y }", "Returned y"),
        ("{ Guard::new(a()) }", "Returned Guard::new(a())"),
        ("{ Box::new(a()) }", "Returned Box::new(a())"),
        ("{ Ok(looks(&a())) }", "Dropped Ok(looks(&a()))"),
    ]);
}

#[test]
fn a_value_can_go_into_a_field() {
    check_ends(&[
        ("{ self.job = Some(a()?); }", "InField self.job"),
        (
            "{ let g = a(); if x { self.job = g; } }",
            "InField self.job, Dropped { let g = a();",
        ),
        ("{ let g = a(); m.list[0] = g; }", "InField m.list[0]"),
        ("{ let g = a(); *m = g; }", "InField *m"),
        // This is a new value, which has it inside.
        (
            "{ let o = Owner { job: a() }; b(); }",
            "Dropped { let o = Owner { job: a() };",
        ),
        (
            "{ let o = Owner { job: a() }; x.push(o); }",
            "GivenTo x.push(o)",
        ),
        (
            "{ let job = a(); Owner { job, y: 1 } }",
            "Returned Owner { job, y: 1 }",
        ),
    ]);
}

#[test]
fn there_is_only_a_value_if_it_went_well() {
    check_ends(&[
        (
            "{ let Ok(g) = a() else { return b(); }; takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ if let Ok(g) = a() { takes(g); } else { b(); } c(); }",
            "GivenTo takes(g)",
        ),
        (
            "{ if let Ok(g) = a() { b(g.id()); } }",
            "Dropped if let Ok(g) = a() { b(g.id()); }",
        ),
        (
            "{ if let Some(Ok(g)) = a() { takes(g); } }",
            "GivenTo takes(g)",
        ),
        (
            "{ if let Err(e) = a() { return b(e); } c(); }",
            "Dropped if let Err(e) = a() { return b(e); }",
        ),
        (
            "{ match a() { Ok(g) => takes(g), Err(e) => return b(e) } }",
            "GivenTo takes(g)",
        ),
        (
            "{ match a() { Ok(g) => takes(g), _ => return } }",
            "GivenTo takes(g)",
        ),
        (
            "{ match a() { None => return, Some(g) => takes(g) } }",
            "GivenTo takes(g)",
        ),
        (
            "{ match a() { Ok(None) | Err(_) => return, Ok(Some(g)) => takes(g) } }",
            "GivenTo takes(g)",
        ),
        (
            "{ match a() { Ok(g) if x => takes(g), Ok(g) => b(&g), Err(_) => return } }",
            "GivenTo takes(g), Dropped Ok(g) => b(&g),",
        ),
        (
            "{ let g = match a() { Ok(g) => g, Err(e) => return b(e) }; takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let r = a(); if r.is_err() { return; } takes(r); }",
            "GivenTo takes(r)",
        ),
        (
            "{ let r = a(); if !r.is_ok() { return; } takes(r); }",
            "GivenTo takes(r)",
        ),
        (
            "{ let r = a(); if let Err(e) = &r { return; } takes(r); }",
            "GivenTo takes(r)",
        ),
        (
            "{ let r = a(); if matches!(r, Err(_)) { return; } takes(r); }",
            "GivenTo takes(r)",
        ),
        (
            "{ let r = a(); b(); let g = r?; takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let r = a(); if r.as_ref().is_err() { return; } takes(r); }",
            "GivenTo takes(r)",
        ),
        (
            "{ if let Ok([g, h]) = a() { takes(g); takes(h); } }",
            "GivenTo takes(g), GivenTo takes(h), Dropped if let Ok([g, h]) = a() { takes(g); takes(h); }",
        ),
        (
            "{ let r = a(); if x.is_err() { return; } takes(r); }",
            "Dropped return, GivenTo takes(r)",
        ),
        (
            "{ let g = a().map_err(|e| b(e))?; takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = a().unwrap_or_else(|e| b(e)); takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = a().transpose()?; takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ if let Ok(Pair { g, .. }) = a() { takes(g); } }",
            "Dropped .., GivenTo takes(g)",
        ),
        (
            "{ if let Ok(Some(g)) = a() { takes(g); } }",
            "GivenTo takes(g)",
        ),
        // Some values do not fit this, so they are dropped there.
        (
            "{ if let Ok(5) = a() { b(); } else { return; } }",
            "Dropped if let Ok(5) = a() { b(); } else { return; }",
        ),
    ]);
}

/// If a call that got the value gives an error, the value is gone. If the first call gives one,
/// there never was a value.
#[test]
fn an_error_can_drop_a_value() {
    check_ends(&[
        (
            "{ let g = a(); match timeout(d, g).await { Ok(r) => takes(r), Err(_) => return b() } }",
            "Dropped timeout(d, g).await, GivenTo takes(r)",
        ),
        (
            "{ let g = a(); let r = timeout(d, g).await?; takes(r); }",
            "Dropped timeout(d, g).await?, GivenTo takes(r)",
        ),
        (
            "{ let g = a(); let r = timeout(d, g).await??; takes(r); }",
            "Dropped timeout(d, g).await?, GivenTo takes(r)",
        ),
        (
            "{ let g = a(); if let Ok(r) = timeout(d, g).await { takes(r); } }",
            "Dropped timeout(d, g).await, GivenTo takes(r)",
        ),
        (
            "{ let g = a(); let r = timeout(d, g).await; if r.is_err() { return; } takes(r); }",
            "Dropped r, GivenTo takes(r)",
        ),
        (
            "{ let g = a(); let r = timeout(d, g).await; let r = r.map_err(E::from)?; takes(r); }",
            "Dropped r.map_err(E::from)?, GivenTo takes(r)",
        ),
        (
            "{ let g = a(); let r = timeout(d, g).await.unwrap_or_default(); takes(r); }",
            "Dropped timeout(d, g).await.unwrap_or_default(), GivenTo takes(r)",
        ),
        (
            "{ let c = Conn::open(a()?)?; takes(c); }",
            "Dropped Conn::open(a()?)?, GivenTo takes(c)",
        ),
        (
            "{ let g = a().await?; let c = Conn::open(g).await?; takes(c); }",
            "Dropped Conn::open(g).await?, GivenTo takes(c)",
        ),
        (
            "{ let g = a()?; let c = start(g)?; takes(c); }",
            "Dropped start(g)?, GivenTo takes(c)",
        ),
        (
            "{ let g: Guard = a()?.try_into()?; takes(g); }",
            "Dropped a()?.try_into()?, GivenTo takes(g)",
        ),
        // Nobody asks for an error, or it is a panic.
        (
            "{ let g = a(); let r = timeout(d, g).await; takes(r); }",
            "GivenTo takes(r)",
        ),
        (
            "{ let g = a(); let r = timeout(d, g).await.unwrap(); takes(r); }",
            "GivenTo takes(r)",
        ),
        // It is still there.
        (
            "{ let mut g = a(); timeout(d, &mut g).await?; takes(g); }",
            "Dropped timeout(d, &mut g).await?, GivenTo takes(g)",
        ),
        // These cannot fail, so this is the error of the first call.
        ("{ let g = Some(a()?); takes(g); }", "GivenTo takes(g)"),
        (
            "{ let g = Box::pin(a()).await?; takes(g); }",
            "GivenTo takes(g)",
        ),
        ("{ let g = wrap(a()?); takes(g); }", "GivenTo takes(g)"),
        // Without a connection, there is nothing to close.
        (
            "{ let g = timeout(d, a()).await??; takes(g); }",
            "GivenTo takes(g)",
        ),
        // An `.await` is no end by itself.
        ("{ let task = a(); task.await?; }", "Dropped task.await?"),
        // It is over before that.
        ("{ let g = a(); g.z(); timeout(d, g).await?; }", ""),
    ]);
    let ends_of_call = |name: &'static str, body: &str| {
        ends_of(body, move |cx| cx.find(|code| code.is_call_to(name))[0])
    };
    let task = "tokio::spawn";
    for (name, body, expected) in [
        (
            task,
            "{ let r = timeout(d, tokio::spawn(work())).await??; takes(r); }",
            "Dropped timeout(d, tokio::spawn(work())).await?, GivenTo takes(r)",
        ),
        (
            "crate::connect",
            "{ let c = timeout(d, connect()).await??; takes(c); }",
            "GivenTo takes(c)",
        ),
        (
            "crate::connect",
            "{ let c = connect(); let c = timeout(d, c).await??; takes(c); }",
            "GivenTo takes(c)",
        ),
        (
            "crate::connect",
            "{ let c = connect().await?; let g = timeout(d, c).await?; takes(g); }",
            "Dropped timeout(d, c).await?, GivenTo takes(g)",
        ),
    ] {
        assert_eq!(ends_of_call(name, body), expected, "{body}");
    }
}

/// Only one branch of a `select!` runs, and all that the others wait for is dropped.
#[test]
fn a_value_can_go_through_a_select() {
    check_ends(&[
        (
            "{ let g = select! { g = a() => g?, _ = b() => return }; takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = select! { g = a() => g?, _ = b() => return }; c(); }",
            "Dropped { let g = select! { g = a() => g?, _ = b() => return };",
        ),
        (
            "{ select! { g = a() => takes(g), _ = b() => c() } }",
            "GivenTo takes(g)",
        ),
        (
            "{ select! { g = a() => c(), _ = b() => c() } }",
            "Dropped g = a() => c()",
        ),
        (
            "{ select! { _ = a() => c(), _ = b() => c() } }",
            "Dropped _ = a() => c()",
        ),
        (
            "{ select! { _ = b() => c(), Ok(g) = a() => return takes(g), else => c() } }",
            "GivenTo takes(g)",
        ),
        (
            "{ let r = select! { g = a() => Some(g), _ = b() => None }; r }",
            "Returned r",
        ),
        ("{ select! { g = a() => g, _ = b() => c() } }", "Returned g"),
        (
            "{ loop { select! { g = a() => list.push(g), _ = b() => break } } }",
            "GivenTo list.push(g)",
        ),
        // Somebody else was faster, and the value was there before.
        (
            "{ let g = a(); select! { r = g => takes(r), _ = b() => c() } }",
            "GivenTo takes(r), Dropped select! { r = g => takes(r), _ = b() => c() }",
        ),
        (
            "{ let g = a(); select! { r = timeout(d, g) => takes(r?), _ = b() => c() } }",
            "Dropped r?, GivenTo takes(r?), Dropped select! { r = timeout(d, g) => takes(r?), _ = b() => c() }",
        ),
        (
            "{ let g = a(); select! { r = g => takes(r), default => c() } }",
            "GivenTo takes(r), Dropped select! { r = g => takes(r), default => c() }",
        ),
        (
            "{ let g = a(); select! { r = g => takes(r), complete => c() } }",
            "GivenTo takes(r)",
        ),
        (
            "{ let g = a(); select! { r = g => takes(r) } }",
            "GivenTo takes(r)",
        ),
        (
            "{ let g = a(); select! { r = g => takes(r), _ = z() => c() } }",
            "GivenTo takes(r)",
        ),
        // The `z()` came first.
        (
            "{ let g = a(); let h = g; z(); select! { r = h => takes(r), _ = b() => c() } }",
            "",
        ),
        // It is only borrowed.
        (
            "{ let mut g = a(); select! { r = &mut g => c(), _ = b() => c() } takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = a(); select! { r = g.wait() => c(), _ = b() => c() } takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = a(); select! { recv(g) -> r => c(), default => c() } takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = a(); select! { send(s, g) -> _ => c() } }",
            "GivenTo send(s, g)",
        ),
    ]);
    let ends_of_call = |name: &'static str, body: &str| {
        ends_of(body, move |cx| cx.find(|code| code.is_call_to(name))[0])
    };
    for (name, body, expected) in [
        (
            "tokio::spawn",
            "{ select! { r = tokio::spawn(work()) => takes(r), _ = b() => c() } }",
            "GivenTo takes(r), Dropped select! { r = tokio::spawn(work()) => takes(r), _ = b() => c() }",
        ),
        // Without a connection, there is nothing to close.
        (
            "crate::connect",
            "{ let c = connect(); select! { r = c => takes(r), _ = b() => c() } }",
            "GivenTo takes(r)",
        ),
        (
            "crate::connect",
            "{ select! { r = timeout(d, connect()) => takes(r?), _ = b() => c() } }",
            "GivenTo takes(r?)",
        ),
    ] {
        assert_eq!(ends_of_call(name, body), expected, "{body}");
    }
}

#[test]
fn each_part_of_a_value_has_an_end() {
    check_ends(&[
        (
            "{ let (g, _) = a(); takes(g); }",
            "Dropped _, GivenTo takes(g)",
        ),
        (
            "{ if let Ok((g, _)) = a() { takes(g); } }",
            "Dropped _, GivenTo takes(g)",
        ),
        (
            "{ let Owner { job, .. } = a(); takes(job); }",
            "Dropped .., GivenTo takes(job)",
        ),
        (
            "{ let Owner { job, other: _ } = a(); takes(job); }",
            "Dropped _, GivenTo takes(job)",
        ),
        (
            "{ let o = a(); match o { A(g, _) => takes(g), B(g) => d(g) } }",
            "Dropped _, GivenTo takes(g), GivenTo d(g)",
        ),
        (
            "{ match a() { Ok(A(g)) => takes(g), Err(_) => return, Ok(B(g)) => d(g) } }",
            "GivenTo takes(g), GivenTo d(g)",
        ),
        (
            "{ match a() { Level::None => b(), Level::Ok(g) => takes(g), Level::Late(g) => d(g) } }",
            "GivenTo takes(g), GivenTo d(g), Dropped match a() { Level::None => b(), Level::Ok(g) => takes(g), Level::Late(g) => d(g) }",
        ),
        (
            "{ for (_, g) in a() { takes(g); } }",
            "Dropped _, GivenTo takes(g)",
        ),
        // This is about something else.
        ("{ let (g, _) = (a(), b()); takes(g); }", "GivenTo takes(g)"),
        (
            "{ match a() { Ok(g) => takes(g), Err((_, e)) => b(e) } }",
            "GivenTo takes(g)",
        ),
        (
            "{ let g = a(); let (h, _) = b(); takes(g); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let (tx, rx) = a(); takes(rx); b(&tx); }",
            "GivenTo takes(rx), Dropped { let (tx, rx) = a();",
        ),
        (
            "{ let (g, h) = (a(), b()); takes(g); c(&h); }",
            "GivenTo takes(g)",
        ),
        (
            "{ let Pair { g, h: Some(i) } = a() else { return }; takes(g); takes(i); }",
            "Dropped let Pair { g, h: Some(i) } = a() else { return };, GivenTo takes(g), GivenTo takes(i)",
        ),
        ("{ let (A(g) | B(g)) = a(); takes(g); }", "GivenTo takes(g)"),
        (
            "{ if let Ok((g, h)) = a() { takes(h); takes(g); } }",
            "GivenTo takes(h), GivenTo takes(g)",
        ),
        // Somebody else has it for some time.
        (
            "{ let mut g = a(); if let Some(h) = g.take() { takes(h); } }",
            "GivenTo takes(h)",
        ),
    ]);
}

#[test]
fn a_way_where_it_is_done_has_no_end() {
    check_ends(&[
        ("{ let g = a(); g.z(); b(); }", ""),
        (
            "{ let g = a(); if x { g.z(); } b(); }",
            "Dropped { let g = a();",
        ),
        ("{ let g = a(); if x { return; } g.z(); }", "Dropped return"),
        ("{ let g = a()?; b()?; g.z()?; }", "Dropped b()?"),
        ("{ a().z(); }", ""),
        ("{ let g = a(); z(g); }", ""),
    ]);
}

/// A variable or an input also has a value, from there on.
#[test]
fn a_variable_can_be_asked_too() {
    fn input(cx: FileCx<'_>) -> Code<'_> {
        let functions = cx.functions().into_iter();
        let mut inputs = functions.flat_map(Code::params);
        inputs.find(|input| input.name() == "x").unwrap()
    }
    fn used(cx: FileCx<'_>) -> Code<'_> {
        cx.find(|code| code.is_call_to("b"))[0]
            .arg(0)
            .unwrap()
            .unwrapped()
    }
    fn created(cx: FileCx<'_>) -> Code<'_> {
        cx.find(|code| matches!(code.kind(), Kind::Let { .. }))[0]
    }
    for (body, by_input, by_use, by_let) in [
        (
            "{ let y = 1; b(x); }",
            "GivenTo b(x)",
            "GivenTo b(x)",
            "Dropped { let y = 1;",
        ),
        (
            "{ let y = x; b(&y); takes(y); }",
            "GivenTo takes(y)",
            "GivenTo takes(y)",
            "GivenTo takes(y)",
        ),
    ] {
        assert_eq!(ends_of(body, input), by_input, "{body}");
        assert_eq!(ends_of(body, used), by_use, "{body}");
        assert_eq!(ends_of(body, created), by_let, "{body}");
    }
}

#[test]
fn all_code_with_a_value() {
    for (body, expected) in [
        ("{ let g = a()?; g.b(); c(&g); }", "a() a()? g g"),
        ("{ let g = a(); let h = Some(g); c(h); }", "a() g Some(g) h"),
        ("{ let g = a(); let g = b(g); c(g); }", "a() g"),
        (
            "{ let g = a(); spawn(move || g.b()); }",
            "a() g move || g.b()",
        ),
        ("{ match a() { Ok(g) => c(g), Err(e) => d(e) } }", "a() g"),
        (
            "{ if x { let g = a(); c(g) } else { let g = b(); c(g) } }",
            "a() g",
        ),
        ("{ let y = a().len(); b(y); }", "a()"),
        ("{ Ok(a()) }", "a() Ok(a())"),
        (
            "{ let g = select! { g = a() => g?, _ = b() => return }; c(g); }",
            "a() g g? g",
        ),
        (
            "{ let r = futures::select! { r = a() => { d(); Some(r) } complete => None }; c(&r); }",
            "a() r Some(r) r",
        ),
        (
            "{ let g = a(); select! { r = g => c(r), _ = b() => d() } }",
            "a() g r",
        ),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let first = cx.find(|code| code.is_call_to("a"))[0];
            let uses: Vec<&str> = first.value_uses().into_iter().map(Code::text).collect();
            out.report(first, uses.join(" "));
        };
        let code = format!("fn f(x: X) -> R {body}");
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected], "{body}");
    }
}

/// Written by somebody who wants us to be slow.
#[test]
fn a_long_function_is_no_problem() {
    let count = 3_000;
    let body = format!(
        "{{ let g0 = a(); {} b(); }}",
        (1..count)
            .map(|n| format!("if x {{ return; }} let g{n} = Some(g{}); ", n - 1))
            .collect::<String>()
    );
    ends(&body);
    let many = |line: &str| line.repeat(count);
    ends(&format!(
        "{{ let g = a(); {} b(); }}",
        many("select! { x = &mut g => c(x), _ = d() => c() } ")
    ));
    ends(&format!(
        "{{ let g = select! {{ g = a() => g, {} }}; b(g); }}",
        many("_ = d() => return, ")
    ));
}
