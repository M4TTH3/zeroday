//! Checks that a comparison says nothing any more once something could have changed the value.

use crate::support;
use zeroday::sdk::{FileCx, Findings, Sign};

const OTHERS: &str = "
    trait Input { fn u32(&mut self) -> Result<u32, E>; fn wipe(&mut self) -> u8; fn size(&self) -> u32; }
    struct File; impl Input for File {
        fn u32(&mut self) -> Result<u32, E> { self.n += 1; Ok(self.n) }
        fn wipe(&mut self) -> u8 { self.n = 0; 1 }
        fn size(&self) -> u32 { self.n }
    }
    trait Numbers { fn number(&mut self) -> u32; }
    struct Page { size: u32, last: u32 }
    impl Page { fn reset(&mut self) { self.size = 0; } fn show(&self) -> u8 { 1 } }
    fn reset(page: &mut Page) { page.size = 0; }
    fn reset_raw(page: *mut Page) { unsafe { (*page).size = 0; } }
    fn pass_on(page: &mut Page) { lib::frob(page); }
    fn dec(n: &mut u32) -> u32 { *n -= 1; *n }
    fn look(page: &Page) {}
    fn see(n: &u32) {}
    fn at<T>(x: T) {}
    macro_rules! decrease { ($x:expr) => { $x -= 1 } }
    macro_rules! wipe { ($x:expr) => { $x.wipe() } }
    macro_rules! show { ($x:expr) => { println!(\"{}\", $x) } }";

/// What is known about the `x` in the first `at(x)`, for a function with these inputs.
fn known(inputs: &str, body: &str) -> String {
    let rule = |cx: FileCx, out: &mut Findings| {
        let value = cx.calls("at")[0].arg(0).unwrap();
        let shown = value.comparisons().into_iter().map(|one| {
            let sign = match one.sign {
                Sign::Less => "<",
                Sign::AtMost => "<=",
                Sign::Equal => "==",
                Sign::NotEqual => "!=",
                Sign::AtLeast => ">=",
                Sign::More => ">",
            };
            match one.other {
                Some(other) => format!("{sign} {}", other.text()),
                None => format!("{sign} {}", one.number().unwrap()),
            }
        });
        out.report(value, shown.collect::<Vec<_>>().join(", "));
    };
    let function = match inputs.split_once("self, ") {
        Some((before, rest)) => {
            format!(
                "struct S<'a> {{ size: u32, list: Vec<u32>, page: &'a mut Page, r: lib::Reader }}
                impl S<'_> {{ fn f({before}self, {rest}) {{ {body} }} }}"
            )
        }
        None => format!("fn f({inputs}) {{ {body} }}"),
    };
    let code = format!("{OTHERS} {function}");
    support::messages(&[("src/lib.rs", &code)], rule).remove(0)
}

/// The inputs of a function, its body, and what is known.
#[track_caller]
fn check_all(cases: &[(&str, &str, &str)]) {
    let mut wrong = String::new();
    for (inputs, body, expected) in cases {
        let found = known(inputs, body);
        if found != *expected {
            wrong += &format!("{inputs}: {body}\n  is:  {found}\n  not: {expected}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// What parsers look like. The second number is not the first one.
#[test]
fn reading_twice_gives_two_numbers() {
    let two = "let w = d.u32()?; let h = d.u32()?; if w == 0 { return; } at(h);";
    let direct = "if d.u32()? == 0 { return; } at(d.u32()?);";
    for inputs in [
        "d: &mut lib::Decoder",
        "mut d: lib::Decoder",
        "d: &mut impl Input",
        "d: &mut dyn Input",
        "mut d: lib::Decoder<'_>",
    ] {
        check_all(&[(inputs, two, ""), (inputs, direct, "")]);
    }
    check_all(&[
        (
            "&mut self, x: u8",
            "if self.r.u32()? == 0 { return; } at(self.r.u32()?);",
            "",
        ),
        (
            "mut rng: lib::Rng",
            "let a = rng.gen(); let b = rng.gen(); if a == 0 { return; } at(b);",
            "",
        ),
        (
            "cursor: &mut lib::Cursor",
            "if cursor.leb128() == 0 { return; } at(cursor.leb128());",
            "",
        ),
        // Nobody here says what this does.
        (
            "d: &mut impl Numbers",
            "if d.number() == 0 { return; } at(d.number());",
            "",
        ),
        (
            "args: &mut lib::Args",
            "if args.value()? == 0 { return; } at(args.value()?);",
            "",
        ),
        (
            "x: u8",
            "let mut d = lib::open(x); if d.u32()? == 0 { return; } at(d.u32()?);",
            "",
        ),
        (
            "d: &mut lib::Decoder",
            "let w = d.u32()?; if w == 0 { return; } at(w);",
            "!= 0",
        ),
        // The other side is what it gave there.
        (
            "d: &mut lib::Decoder, n: u32",
            "if n < d.u32()? { at(n); }",
            "< d.u32()?",
        ),
        (
            "d: &mut lib::Decoder, n: u32",
            "if n < d.u32()? { d.reset(); at(n); }",
            "",
        ),
        // These only look.
        (
            "d: &mut lib::Decoder",
            "if d.len() == 0 { return; } at(d.len());",
            "!= 0",
        ),
        (
            "d: &mut impl Input",
            "if d.size() == 0 { return; } at(d.size());",
            "!= 0",
        ),
        (
            "d: &lib::Header",
            "if d.width() == 0 { return; } at(d.width());",
            "!= 0",
        ),
        (
            "mut list: Vec<u32>",
            "if list.capacity() == 0 { return; } at(list.capacity());",
            "!= 0",
        ),
    ]);
}

#[test]
fn a_method_can_change_it_and_give_something() {
    let list = "mut list: Vec<u32>, mut buf: lib::BytesMut, mut m: HashMap<u8, u32>";
    let item = |change: &str| {
        let body = format!("if list[0] > 0 {{ {change} at(list[0]); }}");
        known(list, &body)
    };
    for change in [
        "for x in list.iter_mut() { *x = 0; }",
        "if let Some(x) = list.get_mut(0) { *x = 0; }",
        "*list.first_mut().unwrap() = 0;",
        "let all = list.as_mut_slice(); all[0] = 0;",
        "let rest = list.split_off(0);",
        "let old = list.frob();",
        "lib::frob(&mut list);",
        "let sum = list.drain(..).sum();",
    ] {
        assert_eq!(item(change), "", "{change}");
    }
    for change in [
        "let first = list.first();",
        "for x in list.iter() { show(x); }",
        "for x in &list { show(x); }",
        "let all = list.clone();",
        "lib::frob(&list);",
        "println!(\"{:?} {}\", list, list.len());",
        "let has = list.contains(&1);",
        "let sum = list.iter().map(|x| x + 1).sum();",
    ] {
        assert_eq!(item(change), "> 0", "{change}");
    }
    check_all(&[
        (
            list,
            "if list.len() > 0 { let rest = list.split_off(0); at(list.len()); }",
            "",
        ),
        (
            list,
            "if list.len() > 0 { let old = list.frob(); at(list.len()); }",
            "",
        ),
        // The items change, but there are as many as before.
        (
            list,
            "if list.len() > 0 { for x in list.iter_mut() { *x = 0; } at(list.len()); }",
            "> 0",
        ),
        (
            list,
            "if list.len() > 0 { list.sort(); at(list.len()); }",
            "> 0",
        ),
        (
            list,
            "if buf.len() > 0 { let head = buf.split_to(4); at(buf.len()); }",
            "",
        ),
        (
            list,
            "if buf.len() > 0 { let kind = buf.get_u8(); at(buf.len()); }",
            "",
        ),
        (
            list,
            "if buf.len() > 0 { let data = buf.copy_to_bytes(3); at(buf.len()); }",
            "",
        ),
        (
            list,
            "if buf.len() > 0 { let kind = buf.is_empty(); at(buf.len()); }",
            "> 0",
        ),
        (
            list,
            "if m[&1] > 0 { *m.entry(1).or_default() -= 1; at(m[&1]); }",
            "",
        ),
        (
            list,
            "if m[&1] > 0 { let all = m.values_mut(); at(m[&1]); }",
            "",
        ),
        (
            list,
            "if m[&1] > 0 { let all = m.values(); at(m[&1]); }",
            "> 0",
        ),
        (
            "mut a: Option<Page>",
            "if a.size > 0 { let b = a.get_or_insert(x); at(a.size); }",
            "",
        ),
        (
            "mut a: lib::A",
            "if a.b.size > 0 { let b = a.b.as_mut(); b.clear(); at(a.b.size); }",
            "",
        ),
        (
            "mut a: lib::A",
            "if a.b.size > 0 { let b = a.b.as_ref(); at(a.b.size); }",
            "> 0",
        ),
        (
            "s: &mut impl Input",
            "if s.size() > 0 { let y = s.wipe(); at(s.size()); }",
            "",
        ),
        (
            "s: &mut dyn Input",
            "if s.n > 0 { let y = s.wipe(); at(s.n); }",
            "",
        ),
        (
            "s: &mut dyn Input",
            "if s.left > 0 { let y = s.wipe(); at(s.left); }",
            "> 0",
        ),
        (
            "s: &mut dyn Input",
            "if s.n > 0 { let y = s.size(); at(s.n); }",
            "> 0",
        ),
        (
            "s: &mut dyn Numbers",
            "if s.left > 0 { let y = s.number(); at(s.left); }",
            "",
        ),
        // A plain number has no such methods.
        ("mut n: u32", "if n > 0 { let y = n.frob(); at(n); }", "> 0"),
        ("mut n: u32", "if n > 0 { let y = n.max(3); at(n); }", "> 0"),
        (
            "page: &Page, x: &lib::X",
            "if x.size > 0 { let y = x.frob(); at(x.size); }",
            "> 0",
        ),
        // Another part of it.
        (
            "mut a: lib::A",
            "if a.size > 0 { let y = a.reader.frob(); at(a.size); }",
            "> 0",
        ),
    ]);
}

#[test]
fn a_change_can_go_through_another_name() {
    let page = "page: &mut Page, opt: &mut Option<u32>";
    check_all(&[
        (
            "&mut self, x: u8",
            "if self.size > 0 { let Self { size, .. } = self; *size = 0; at(self.size); }",
            "",
        ),
        (
            "&mut self, x: u8",
            "if self.size > 0 { let Self { size, .. } = self; see(size); at(self.size); }",
            "> 0",
        ),
        (
            page,
            "if page.size > 0 { let Page { size, .. } = page; *size = 0; at(page.size); }",
            "",
        ),
        (
            page,
            "if page.size > 0 { match page { Page { size, .. } => *size = 0 } at(page.size); }",
            "",
        ),
        (
            page,
            "if page.size > 0 { match page { Page { size, .. } => at2(*size) } at(page.size); }",
            "> 0",
        ),
        (
            "one: &mut Option<lib::X>",
            "if one.size > 0 { if let Some(x) = one { x.frob(); } at(one.size); }",
            "",
        ),
        (
            "one: &mut Option<lib::X>",
            "if one.size > 0 { if let Some(x) = one { x.is_new(); } at(one.size); }",
            "> 0",
        ),
        (
            page,
            "if page.size > 0 { let other: &mut Page = page; other.size = 0; at(page.size); }",
            "",
        ),
        (
            page,
            "if opt.unwrap() > 0 { if let Some(n) = opt { *n = 0; } at(opt.unwrap()); }",
            "",
        ),
        (
            page,
            "if opt.unwrap() > 0 { if let Some(n) = opt { see(n); } at(opt.unwrap()); }",
            "> 0",
        ),
        (
            "mut page: Page",
            "if page.size > 0 { let Page { ref mut size, .. } = page; *size = 0; at(page.size); }",
            "",
        ),
        (
            "mut page: Page",
            "if page.size > 0 { let Page { size, .. } = page; at(page.size); }",
            "> 0",
        ),
        // Nobody wrote down what it is.
        (
            "mut pages: lib::Pages",
            "let page = lib::page(&mut pages); if page.size > 0 { reset(page); at(page.size); }",
            "",
        ),
        (
            "mut pages: lib::Pages",
            "let page = lib::page(&mut pages); if page.size > 0 { page.reset(); at(page.size); }",
            "",
        ),
        (
            "mut pages: lib::Pages",
            "let page = lib::page(&mut pages); if page.size > 0 { page.frob()?; at(page.size); }",
            "",
        ),
        (
            "mut pages: lib::Pages",
            "let page = lib::page(&mut pages); if page.size > 0 { look(page); at(page.size); }",
            "> 0",
        ),
        (
            "mut pages: lib::Pages",
            "let page = lib::page(&pages); if page.size > 0 { page.frob()?; at(page.size); }",
            "> 0",
        ),
        (
            "mut m: HashMap<u8, Page>",
            "let page = m.entry(1).or_default(); if page.size > 0 { reset(page); at(page.size); }",
            "",
        ),
        (page, "if page.size > 0 { reset(page); at(page.size); }", ""),
        (
            page,
            "if page.size > 0 { pass_on(page); at(page.size); }",
            "",
        ),
        (
            page,
            "if page.size > 0 { lib::frob(page); at(page.size); }",
            "",
        ),
        (
            page,
            "if page.size > 0 { lib::frob(page.size); at(page.size); }",
            "> 0",
        ),
        (
            page,
            "if page.size > 0 { look(page); page.show(); at(page.size); }",
            "> 0",
        ),
        (
            "&mut self, x: u8",
            "if self.page.size > 0 { reset(self.page); at(self.page.size); }",
            "",
        ),
        (
            "&mut self, x: u8",
            "if self.page.size > 0 { look(self.page); at(self.page.size); }",
            "> 0",
        ),
        (
            "p: *mut Page",
            "if (*p).size > 0 { reset_raw(p); at((*p).size); }",
            "",
        ),
        (
            "p: *mut Page",
            "if (*p).size > 0 { lib::frob(p); at((*p).size); }",
            "",
        ),
        (
            "p: *const Page",
            "if (*p).size > 0 { lib::frob(p); at((*p).size); }",
            "> 0",
        ),
        (
            page,
            "if page.size > 0 { let mut w = Writer { page }; w.clear(); at(page.size); }",
            "",
        ),
        ("n: &mut u32", "if *n > 0 { lib::frob(n); at(*n); }", ""),
        ("n: &mut u32", "if *n > 0 { lib::frob(*n); at(*n); }", "> 0"),
        ("n: u32", "if n > 0 { lib::frob(n); at(n); }", "> 0"),
        (
            "x: &lib::X",
            "let n = x.count(); if n > 0 { lib::frob(n); at(n); }",
            "> 0",
        ),
    ]);
}

#[test]
fn signed_numbers_can_pass_zero() {
    check_all(&[
        ("mut s: i32", "if s < 0 { s /= 10; at(s); }", ""),
        ("mut s: i32", "if s < 0 { s %= 10; at(s); }", ""),
        ("mut s: i32", "if s < 0 { s &= 10; at(s); }", ""),
        ("mut s: i32", "if s < 5 { s >>= 1; at(s); }", ""),
        (
            "mut k: i32, other: i32",
            "if k > 64 { return; } k -= other; at(k);",
            "",
        ),
        (
            "mut k: i32",
            "if k > 64 { return; } k -= 1; at(k);",
            "<= 64",
        ),
        // Nobody wrote the type down.
        (
            "mut k: lib::Size, other: lib::Size",
            "if k > 64 { return; } k -= other; at(k);",
            "",
        ),
        ("mut n: u32", "if n < 64 { n /= 10; at(n); }", "< 64"),
        ("mut n: u32", "if n < 64 { n >>= 1; at(n); }", "< 64"),
        ("mut n: u32", "if n < 64 { n &= 7; at(n); }", "< 64"),
        // A release build starts again at the largest number.
        ("mut n: usize", "if n > 64 { return; } n -= 8; at(n);", ""),
        (
            "mut n: usize",
            "if n > 64 { return; } n -= 0; at(n);",
            "<= 64",
        ),
        (
            "mut n: usize",
            "if n < 8 || n > 64 { return; } n -= 8; at(n);",
            "<= 64",
        ),
        (
            "mut n: usize",
            "if n == 0 || n > 64 { return; } n -= 1; at(n);",
            "<= 64",
        ),
    ]);
}

#[test]
fn others_can_change_it() {
    let own = "struct Queue { list: Mutex<Vec<u8>>, n: AtomicU32, last: u8 }
        impl Queue {
            fn len(&self) -> usize { self.list.lock().unwrap().len() }
            fn count(&self) -> u32 { self.n.load(Relaxed) }
            fn deep(&self) -> u32 { self.count() + 1 }
            fn last(&self) -> u8 { self.last }
            fn pop(&self) {}
        }
        fn f(q: &Queue, a: &AtomicU32, cell: &Cell<u32>) {";
    for (body, expected) in [
        ("if q.len() > 0 { q.pop(); at(q.len()); }", ""),
        ("if q.count() > 0 { at(q.count()); }", ""),
        ("if q.deep() > 0 { at(q.deep()); }", ""),
        ("if q.last() > 0 { q.pop(); at(q.last()); }", "> 0"),
        (
            "if a.fetch_sub(1, Relaxed) > 0 { at(a.fetch_sub(1, Relaxed)); }",
            "",
        ),
        ("if a.swap(1, Relaxed) > 0 { at(a.swap(1, Relaxed)); }", ""),
        ("if cell.take() > 0 { at(cell.take()); }", ""),
        ("let n = q.len(); if n > 0 { q.pop(); at(n); }", "> 0"),
    ] {
        let rule = |cx: FileCx, out: &mut Findings| {
            let value = cx.calls("at")[0].arg(0).unwrap();
            out.report(value, value.comparisons().len().to_string());
        };
        let code = format!("fn at<T>(x: T) {{}} {own} {body} }}");
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(
            found,
            [if expected.is_empty() { "0" } else { "1" }],
            "{body}"
        );
    }
}

#[test]
fn a_change_can_be_in_an_odd_place() {
    check_all(&[
        ("mut n: u32", "if n > dec(&mut n) { at(n); }", ""),
        (
            "mut n: u32",
            "if n > 3 { let p = addr_of_mut!(n); unsafe { *p = 0; } at(n); }",
            "",
        ),
        ("mut n: u32", "if n > 3 { lib::dec!(n); at(n); }", ""),
        ("mut n: u32", "if n > 3 { decrease!(n); at(n); }", ""),
        (
            "s: &mut impl Input",
            "if s.size() > 3 { wipe!(s); at(s.size()); }",
            "",
        ),
        ("mut n: u32", "if n > 3 { show!(n); at(n); }", "> 3"),
        (
            "mut n: u32",
            "if n > 3 { println!(\"{n}\"); log::info!(\"{}\", n); at(n); }",
            "> 3",
        ),
        ("n: u32", "if n > 3 { lib::dec!(n); at(n); }", "> 3"),
        (
            "mut a: u32, mut b: u32",
            "if -(a - b) > 0 { at(-a - b); }",
            "",
        ),
        (
            "mut a: u32, mut b: u32",
            "if -(a - b) > 0 { at(-(a - b)); }",
            "> 0",
        ),
        (
            "mut a: u32, mut b: u32",
            "if a - (b - 1) > 0 { at(a - b - 1); }",
            "",
        ),
    ]);
}
