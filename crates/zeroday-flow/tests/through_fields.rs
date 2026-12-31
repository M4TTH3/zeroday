//! Data that one function puts into a field and another one reads, without a call of both.

mod support;

use support::look;
use zeroday_flow::{Taint, call};

const START: &str =
    "struct Head { start: String, end: String } struct Page { head: Head, name: String }
    struct Key(String); struct Other { end: String } enum Kind { Full { end: String }, Empty }
    fn text() -> String { String::new() }";

fn taint() -> Taint {
    Taint::new()
        .source(call("read"))
        .sink(call("run").arg(0))
        .through_fields()
}

/// How many routes there are with the option, and how many without it.
fn counts(code: &str) -> (usize, usize) {
    let code = format!("{START} {code}");
    let without = Taint::new().source(call("read")).sink(call("run").arg(0));
    let count = |taint| look(&taint, &code).routes.len();
    (count(taint()), count(without))
}

/// Looks at each piece of code after `before`, and compares the [`counts`].
#[track_caller]
fn each_has(expected: (usize, usize), before: &str, codes: &[&str]) {
    let counts = |code: &&str| (counts(&format!("{before} {code}")), code.to_string());
    let wrong: Vec<_> = codes.iter().map(counts).collect();
    let wrong: Vec<_> = wrong.iter().filter(|(n, _)| *n != expected).collect();
    assert!(wrong.is_empty(), "should have {expected:?}: {wrong:#?}");
}

const FILL: &str = "impl Head { fn new() -> Self { Head { start: text(), end: read() } } }";
const GO: &str = "impl Head { fn go(&self) { run(&self.end) } }";

#[test]
fn a_field_can_be_filled_in_one_function_and_read_in_another() {
    let codes = [
        "impl Head { fn go(&self) { run(&self.end) } }",
        "impl Head { fn go(&mut self) { run(&self.end) } }",
        "impl Head { fn go(self) { let Head { end, .. } = self; run(end) } }",
        "impl Head { fn go(self: Box<Self>) { run(&self.end) } }",
        "fn go(head: &Head) { run(&head.end) }",
        "fn go(head: Arc<Head>) { run(&head.end) }",
        "fn go(Head { end, .. }: Head) { run(end) }",
        "impl Head { fn end(&self) -> &str { &self.end } fn go(&self) { run(self.end()) } }",
        "impl Head { fn go(&self) { let end = self.end.clone(); save(&end) } } fn save(x: &str) { run(x) }",
        "trait Go { fn go(&self); } impl Go for Head { fn go(&self) { run(&self.end) } }",
        "impl Head { async fn go(&self) { run(&self.end).await } }",
        "fn go(all: Vec<u8>, head: &Head) { all.iter().for_each(|_| run(&head.end)) }",
        // One type in another.
        "fn page() -> Page { Page { head: Head::new(), name: text() } } fn go(page: &Page) { run(&page.head.end) }",
        "impl From<Head> for Key { fn from(head: Head) -> Self { Key(head.end) } } fn go(key: Key) { run(key.0) }",
        "impl From<Head> for Key { fn from(head: Head) -> Self { Key(head.end) } }
         impl From<Key> for Other { fn from(key: Key) -> Self { Other { end: key.0 } } } fn go(other: Other) { run(other.end) }",
        // The type is somewhere in another one.
        "fn go(all: Vec<Head>) { for head in all { run(head.end) } }",
        "fn go(all: &[Head]) { run(&all[0].end) }",
        "fn go(head: Option<&Head>) { run(&head.unwrap().end) }",
        "fn go((name, head): (String, Head)) { run(head.end) }",
        "type Heads = Vec<Head>; fn go(all: Heads) { run(&all[0].end) }",
        "fn go(all: HashMap<u8, Head>) { run(&all[&1].end) }",
    ];
    each_has((1, 0), FILL, &codes);
    let fills = [
        "fn new() -> Head { let end = read(); Head { start: text(), end } }",
        "fn new() -> Result<Head, Error> { Ok(Head { start: text(), end: read()? }) }",
        "type Result<T> = std::result::Result<T, Error>; fn new() -> Result<Head> { Ok(Head { start: text(), end: read()? }) }",
        "fn new() -> Option<Head> { Some(Head { start: text(), end: read() }) }",
        "async fn new() -> io::Result<Head> { Ok(Head { start: text(), end: read().await? }) }",
        "fn new() -> Head { let mut head = Head { start: text(), end: text() }; head.end = read(); head }",
        "fn fill(head: &mut Head) { head.end = read(); }",
        "impl Head { fn fill(&mut self) { self.end = read(); } }",
        "impl Head { fn fill(&mut self) { self.end.push_str(&read()); } }",
        "impl Head { fn with_end(mut self) -> Self { self.end = read(); self } }",
        "impl Default for Head { fn default() -> Self { Self { start: text(), end: read() } } }",
        "fn new() -> Head { make(read()) } fn make(end: String) -> Head { Head { start: text(), end } }",
        "fn new() -> (Head, usize) { (Head { start: text(), end: read() }, 1) }",
        "fn new() -> (usize, Head) { (1, Head { start: text(), end: read() }) }",
        "fn new(mut all: (u8, Head)) -> (u8, Head) { all.1.end = read(); all }",
        "fn new(x: &[u8]) -> nom::IResult<&[u8], Head> { Ok((x, Head { start: text(), end: read() })) }",
        "type Found = Head; fn new() -> Found { Head { start: text(), end: read() } }",
        "fn new() -> Vec<Head> { vec![Head { start: text(), end: read() }] }",
        "fn new() -> Result<Head, Other> { Ok(Head { start: text(), end: read() }) }",
        // A type in another one.
        "fn new() -> Page { Page { name: text(), head: Head { start: text(), end: read() } } }",
        "struct Book(u8, Option<Head>); fn new() -> Book { Book(1, Some(Head { start: text(), end: read() })) }",
        "fn fill(page: &mut Page) { page.head.end = read(); }",
    ];
    each_has((1, 0), GO, &fills);
    let code = "fn new() -> Result<String, Head> { Err(Head { start: text(), end: read() }) }";
    let code = format!("{START} {GO} {code}");
    assert_eq!(look(&taint().through_errors(), &code).routes.len(), 1);
}

#[test]
fn other_fields_and_types_are_clean() {
    let codes = [
        "impl Head { fn go(&self) { run(&self.start) } }",
        "fn go(other: &Other) { run(&other.end) }",
        "fn go(page: &Page) { run(&page.name) }",
        "fn go((name, head): (String, Head)) { run(name) }",
        "fn go((name, head): (String, Head)) { run(head.start) }",
        "fn go(all: Vec<Head>) { for head in all { run(head.start) } }",
        "fn go(all: Vec<Other>) { for other in all { run(other.end) } }",
        "impl Head { fn go(&mut self) { self.end = text(); run(&self.end) } }",
        "fn go(end: &str) { run(end) }",
        // Nobody knows its type.
        "fn go(head: impl Any) { run(&head.end) }",
        "#[test] fn go(head: &Head) { run(&head.end) }",
    ];
    each_has((0, 0), FILL, &codes);
    let fills = [
        "fn new() -> (Head, String) { (Head { start: text(), end: text() }, read()) }",
        "fn new() -> Page { Page { name: read(), head: Head { start: text(), end: text() } } }",
        "fn new() -> Page { Page { name: text(), head: Head { start: read(), end: text() } } }",
        "fn new() -> Result<Head, Other> { Err(Other { end: read() }) }",
        "fn new() -> lib::Head { lib::Head { start: text(), end: read() } }",
        "fn new(x: &[u8]) -> nom::IResult<&[u8], Head> { Ok((x, Head { start: read(), end: text() })) }",
        "fn new() -> (usize, Head) { (1, Head { start: read(), end: text() }) }",
        // This is not a type of the project.
        "fn new() -> lib::Key { lib::Key { end: read() } } fn all(key: lib::Key) { run(key.end) }",
    ];
    each_has((0, 0), GO, &fills);
    // The data is in the error, and not in a `Head`.
    let code = "fn new() -> Result<Head, String> { Err(read()) } fn go(head: Head) { run(head) }";
    let found = look(&taint().through_errors(), &format!("{START} {code}"));
    assert_eq!(found.routes.len(), 0);
    // Only a test fills it.
    let code = "#[test] fn new() -> Head { Head { start: text(), end: read() } } fn go(head: &Head) { run(&head.end) }";
    assert_eq!(counts(code), (0, 0));
}

#[test]
fn a_field_can_hold_a_function() {
    let code = "struct Job { make: Box<dyn Fn() -> String>, name: String }
        fn new() -> Job { Job { make: Box::new(|| read()), name: text() } }";
    each_has((1, 0), code, &["fn go(job: Job) { run((job.make)()) }"]);
    each_has((0, 0), code, &["fn go(job: Job) { run(job.name) }"]);
}

/// Two functions fill the same field, and one of them does it in more steps.
#[test]
fn the_shortest_way_into_a_field_counts() {
    let short = "fn one() -> Head { Head { start: text(), end: read() } }";
    let long =
        "fn two() -> Head { let a = read(); let b = a; let c = b; Head { start: text(), end: c } }";
    let steps = |code: &str| {
        let found = look(&taint(), &format!("{START} {GO} {code}"));
        assert_eq!(found.routes.len(), 1, "{code}");
        found.routes[0].stops.len()
    };
    assert!(steps(short) < steps(long));
    assert_eq!(steps(&format!("{short} {long}")), steps(short));
    assert_eq!(steps(&format!("{long} {short}")), steps(short));
}

#[test]
fn a_route_through_a_call_of_both_is_shown_once() {
    let code = "impl Head { fn new() -> Self { Head { start: text(), end: read() } } fn go(&self) { run(&self.end) } }
        fn main() { Head::new().go() }";
    assert_eq!(counts(code), (1, 1));
    let found = look(&taint(), &format!("{START} {code}"));
    let stops = &found.routes[0].stops;
    assert!(stops.iter().all(|stop| !stop.is_through_field));
}
