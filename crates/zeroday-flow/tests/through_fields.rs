//! Data that one function puts into a field and another one reads, without a call of both.

mod support;

use std::time::Duration;

use support::{look, project, work_time};
use zeroday_flow::{Options, Taint, call, find_routes};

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
        "fn go() { each(|head: &Head| run(&head.end)) }",
        "fn go() { each(|Head { end, .. }: &Head| run(end)) }",
        "fn go() { each(|(head, _): (&Head, u8)| run(&head.end)) }",
        "fn go() { each(|State(head): State<Head>| async move { run(&head.end) }) }",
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
fn a_server_gives_its_state_to_each_function() {
    let codes = [
        // axum
        "async fn go(State(head): State<Head>) { run(&head.end).await }",
        "async fn go(head: State<Head>) { run(&head.end) }",
        "async fn go(head: State<Head>) { run(&head.0.end) }",
        "async fn go(State(head): State<Arc<Head>>) { run(&head.end) }",
        "async fn go(State(Head { end, .. }): State<Head>) { run(end) }",
        "async fn go(axum::extract::State(head): axum::extract::State<Head>) { run(&head.end) }",
        "async fn go(Extension(head): Extension<Head>) { run(&head.end) }",
        "async fn go(Extension(head): Extension<Arc<Head>>) { run(&head.end) }",
        "async fn go(head: Option<Extension<Head>>) { if let Some(Extension(head)) = head { run(&head.end) } }",
        "type Shared = Arc<Head>; async fn go(State(head): State<Shared>) { run(&head.end) }",
        "type Shared = State<Arc<Head>>; async fn go(State(head): Shared) { run(&head.end) }",
        "fn routes() -> Router { Router::new().route(\"/\", get(|State(head): State<Head>| async move { run(&head.end) })) }",
        // actix
        "async fn go(head: web::Data<Head>) { run(&head.end) }",
        "async fn go(head: web::Data<Head>) { run(&head.get_ref().end) }",
        "async fn go(head: web::Data<Arc<Head>>) { let head = head.into_inner(); run(&head.end) }",
        "async fn go(head: web::ReqData<Head>) { run(&head.end) }",
        // rocket and tauri
        "async fn go(head: &State<Head>) { run(&head.end) }",
        "async fn go(head: &State<Head>) { run(&head.inner().end) }",
        "fn go(head: tauri::State<'_, Head>) { run(&head.end) }",
        // poem
        "async fn go(head: Data<&Head>) { run(&head.end) }",
        "async fn go(Data(head): Data<&Arc<Head>>) { run(&head.end) }",
        // A type in the code says what to give, as in salvo.
        "async fn go(depot: &mut Depot) { let head = depot.obtain::<Head>().unwrap(); run(&head.end) }",
        "async fn go(depot: &mut Depot) { run(&depot.obtain::<Arc<Head>>().unwrap().end) }",
        "async fn go(req: HttpRequest) { run(&req.app_data::<web::Data<Head>>().unwrap().end) }",
        "async fn go(req: Request) { let head = req.extensions().get::<Head>().cloned().unwrap(); run(&head.end) }",
        "async fn go(ctx: &Context<'_>) -> Result<()> { let head = ctx.data::<Arc<Head>>()?; run(&head.end) }",
        "fn go(app: tauri::AppHandle) { run(&app.state::<Mutex<Head>>().lock().unwrap().end) }",
        // Others that only hold it.
        "fn go(head: Option<&Head>) { run(&head.unwrap().end) }",
        "fn go(head: Option<&Head>) { if let Some(head) = head { run(&head.end) } }",
        "fn go(head: &Mutex<Head>) { run(&head.lock().unwrap().end) }",
        "async fn go(State(head): State<Arc<RwLock<Head>>>) { run(&head.write().await.end) }",
        "fn go(head: MutexGuard<'_, Head>) { run(&head.end) }",
    ];
    each_has((1, 0), FILL, &codes);
    let clean = [
        "async fn go(State(head): State<Head>) { run(&head.start) }",
        "async fn go(State(other): State<Other>) { run(&other.end) }",
        // These are from a visitor, and not from the server.
        "async fn go(Json(head): Json<Head>) { run(&head.end) }",
        "async fn go(head: web::Json<Head>) { run(&head.end) }",
        "async fn go(Form(head): Form<Head>) { run(&head.end) }",
        "async fn go(head: web::Query<Head>) { run(&head.end) }",
        "async fn go(req: Request) { let head = req.json::<Head>().await?; run(&head.end) }",
        "fn go(row: Row) { let head = row.get::<Head>(\"head\"); run(&head.end) }",
        "async fn go(depot: &mut Depot) { let other = depot.obtain::<Other>().unwrap(); run(&other.end) }",
        "async fn go(depot: &mut Depot) { let head = depot.obtain::<Head>().unwrap(); run(&head.start) }",
        // This one is not of a library.
        "struct Data<T> { end: String, held: T } fn go(data: Data<Head>) { run(&data.end) }",
        "fn go(heads: Sender<Head>) { run(&heads.end) }",
    ];
    each_has((0, 0), FILL, &clean);
}

#[test]
fn a_library_can_give_a_value_to_each_function() {
    let fills = [
        "fn main() { let head = Head { start: text(), end: read() }; lib::serve(head); }",
        "#[tokio::main] async fn main() { lib::serve(Head { start: text(), end: read() }).await; }",
        "impl Default for Head { fn default() -> Self { Self { start: text(), end: text() } } } fn main() { let mut head = Head::default(); head.end = read(); lib::serve(head); }",
        "fn make(end: String) -> Head { Head { start: text(), end } } fn main() { lib::serve(make(read())) }",
        "fn start(head: Head) { lib::serve(head) } fn main() { start(Head { start: text(), end: read() }) }",
        "fn start(end: String) { lib::serve(Head { start: text(), end }) } fn main() { start(read()) }",
        "fn start(end: String) { next(end) } fn next(end: String) { lib::serve(Head { start: text(), end }) } fn main() { start(read()) }",
        "fn main() { let head = Head { start: text(), end: read() }; Router::new().route(\"/\", get(go)).with_state(head); }",
        "fn main() { let head = Arc::new(Head { start: text(), end: read() }); Router::new().with_state(head.clone()); }",
        "use axum::Router; fn main() { let head = Head { start: text(), end: read() }; Router::new().route(\"/\", get(go)).with_state(Arc::new(head)); }",
        "fn main() { let head = Head { start: text(), end: read() }; Router::new().layer(Extension(Arc::new(head))); }",
        "fn main() { let head = Head { start: text(), end: read() }; HttpServer::new(move || App::new().app_data(web::Data::new(head.clone()))); }",
        "fn main() { let head = web::Data::new(Head { start: text(), end: read() }); HttpServer::new(move || App::new().app_data(head.clone())); }",
        "fn main() { lib::build().manage(Mutex::new(Head { start: text(), end: read() })).launch(); }",
        "fn main() { lib::start(|_| Box::new(Head { start: text(), end: read() })); }",
        "fn main() { lib::start(async move { Ok(Head { start: text(), end: read() }) }); }",
        "fn main() { let end = read(); lib::serve(Extension(Head { start: text(), end })); }",
        "fn start(end: String) { lib::serve(Extension(Head { start: text(), end })) } fn main() { start(read()) }",
        "fn start(head: Head) { lib::serve(Extension(head)) } fn main() { start(Head { start: text(), end: read() }) }",
        "fn main() { let (tx, rx) = channel(); tx.send(Head { start: text(), end: read() }); }",
        "macro_rules! serve { ($x:expr) => { lib::serve($x) } } fn main() { serve!(Head { start: text(), end: read() }); }",
        "fn main() { lib::serve!(Head { start: text(), end: read() }); }",
        "impl lib::App for Head { fn name(&self) {} } fn main() { Head { start: text(), end: read() }.launch() }",
    ];
    each_has((1, 0), GO, &fills);
    let clean = [
        // Nobody else gets it.
        "fn main() { let head = Head { start: text(), end: read() }; save(&head.start); } fn save(x: &str) {}",
        "fn main() { let head = Head { start: text(), end: read() }; lib::show(&head); }",
        "fn main() { let head = Head { start: text(), end: read() }; drop(head); }",
        "fn main() { let head = Some(Arc::new(Head { start: text(), end: read() })); println!(\"{:?}\", head.clone()); }",
        "fn main() { let head = Head { start: text(), end: read() }; lib::serve(head.start); }",
        "fn main() { let head = Head { start: read(), end: text() }; lib::serve(head); }",
        "fn main() { let other = Other { end: read() }; lib::serve(other); }",
        "fn main() { let mut head = Head { start: text(), end: read() }; head.end = text(); lib::serve(head); }",
        "#[test] fn main() { lib::serve(Head { start: text(), end: read() }); }",
        // These only change the list, and nobody else gets it.
        "fn main() { let mut heads = vec![Head { start: text(), end: read() }]; heads.truncate(3); }",
        "fn main() { let mut heads = vec![Head { start: text(), end: read() }]; heads.sort_by(lib::order); }",
    ];
    each_has((0, 0), GO, &clean);
}

#[test]
fn what_is_in_a_field_only_goes_on_to_the_next_one_for_sure() {
    let go = "fn go(page: &Page) { run(&page.name) }";
    let sure = [
        "fn page(head: &Head) -> Page { Page { head: other(), name: head.end.clone() } }",
        "fn page(head: &Head) -> Page { let name = format!(\"{}!\", head.end); Page { head: other(), name } }",
        "fn page(head: &Head) -> Page { Page { head: other(), name: same(&head.end) } } fn same(x: &str) -> String { x.trim().to_owned() }",
        "fn main(head: Head) { lib::serve(Page { head: other(), name: head.end }) }",
    ];
    each_has((1, 0), &format!("{FILL} {go}"), &sure);
    let guessed = [
        "fn page(head: &Head) -> Page { Page { head: other(), name: lib::load(&head.end) } }",
        "async fn page(head: &Head) -> Page { let answer = head.end.fetch(URL).await; Page { head: other(), name: answer.token() } }",
        "fn page(head: &Head) -> Page { Page { head: other(), name: load(&head.end) } } fn load(x: &str) -> String { lib::load(x) }",
        "fn page(head: &Head) -> Page { Page { head: other(), name: load(&head.end).trim().into() } } fn load(x: &str) -> String { lib::load(x) }",
        "fn page(head: &Head, page: &mut Page) { page.name = lib::load(&head.end); }",
        "fn main(head: Head) { lib::serve(Page { head: other(), name: lib::load(head.end) }) }",
    ];
    each_has((0, 0), &format!("{FILL} {go}"), &guessed);
    // There is another way without a guess.
    let both = [
        "fn page(head: &Head) -> Page { let mut name = lib::load(&head.end); name.push_str(&head.end); Page { head: other(), name } }",
        "fn page(head: &Head) -> Page { let name = if a() { lib::load(&head.end) } else { head.end.clone() }; Page { head: other(), name } }",
        "fn page(head: &Head) -> Page { let name = format!(\"{}{}\", lib::load(&head.end), head.end); Page { head: other(), name } }",
    ];
    each_has((1, 0), &format!("{FILL} {go}"), &both);
    // A guess on the way to the first field, and on the way from the last one.
    let codes = [
        "fn new() -> Head { Head { start: text(), end: lib::load(read()) } } fn go(head: &Head) { run(&head.end) }",
        "fn new() -> Head { Head { start: text(), end: read() } } fn go(head: &Head) { run(lib::load(&head.end)) }",
        "fn new() -> Head { Head { start: text(), end: lib::load(read()) } } fn page(head: &Head) -> Page { Page { head: other(), name: head.end.clone() } } fn go(page: &Page) { run(&page.name) }",
    ];
    each_has((1, 0), "", &codes);
}

#[test]
fn other_fields_and_types_are_clean() {
    let codes = [
        "impl Head { fn go(&self) { run(&self.start) } }",
        "fn go(other: &Other) { run(&other.end) }",
        "fn go() { each(|head: &Head| run(&head.start)) }",
        "fn go() { each(|Head { start, .. }: &Head| run(start)) }",
        "fn go() { each(|(head, _): (&Head, u8)| run(&head.start)) }",
        "fn go() { each(|State(head): State<Head>| async move { run(&head.start) }) }",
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

#[test]
fn a_type_can_be_in_a_list_or_in_another_type() {
    let reads = [
        "fn go(heads: &[Head]) { run(&heads[0].end) }",
        "fn go(heads: [Head; 2]) { run(&heads[1].end) }",
        "fn go(heads: &Vec<Head>, n: usize) { run(&heads[n].end) }",
        "fn go(heads: &[Head]) { for head in heads { run(&head.end) } }",
        "fn go(heads: Vec<Head>) { heads.iter().for_each(|head| run(&head.end)) }",
        "fn go(heads: Vec<Head>) { let head = heads.first().unwrap(); run(&head.end) }",
        "fn go(heads: &[Head]) { if let [head, ..] = heads { run(&head.end) } }",
        "fn go(heads: &[Head]) { let ends: Vec<_> = heads.iter().map(|head| head.end.clone()).collect(); run(&ends[0]) }",
        "fn go(heads: Vec<Arc<Head>>) { run(&heads[0].end) }",
        "fn go(heads: Option<Vec<Head>>) { run(&heads.unwrap()[0].end) }",
        "fn go(heads: impl Iterator<Item = Head>) { for head in heads { run(&head.end) } }",
        "fn go(heads: Box<dyn Iterator<Item = Head>>) { heads.for_each(|head| run(&head.end)) }",
        "async fn go(mut heads: impl Stream<Item = Head>) { while let Some(head) = heads.next().await { run(&head.end) } }",
        "type Heads = Vec<Head>; fn go(all: Heads) { run(&all[0].end) }",
        "fn go(head: impl Deref<Target = Head>) { run(&head.end) }",
        "fn go(head: impl AsRef<Head>) { run(&head.as_ref().end) }",
        "fn go(mut heads: VecDeque<Head>) { while let Some(head) = heads.pop_front() { run(&head.end) } }",
        "fn go(both: (Head, u8)) { run(&both.0.end) }",
        "fn go((head, _): (&Head, u8)) { run(&head.end) }",
        "fn go(heads: &[(u8, Head)]) { for (_, head) in heads { run(&head.end) } }",
        "fn go(heads: &HashMap<String, Head>) { run(&heads.get(\"a\").unwrap().end) }",
        "fn go(heads: &HashMap<String, Head>) { for (_, head) in heads { run(&head.end) } }",
        "fn go(head: Result<Head, Error>) { if let Ok(head) = head { run(&head.end) } }",
        // In a type of the project.
        "fn go(page: &Page) { run(&page.head.end) }",
        "fn go(pages: &[Page]) { run(&pages[0].head.end) }",
        "impl Page { fn go(&self) { run(&self.head.end) } }",
        "impl Page { fn go(&self) { let head = &self.head; run(&head.end) } }",
        "struct Book { heads: Vec<Head> } fn go(book: &Book) { run(&book.heads[0].end) }",
        "struct Book { head: Option<Box<Head>> } fn go(book: &Book) { run(&book.head.as_ref().unwrap().end) }",
        "struct Book { heads: HashMap<u8, Head> } fn go(book: &Book) { run(&book.heads[&1].end) }",
        "struct Book(u8, Head); fn go(book: &Book) { run(&book.1.end) }",
        "struct Book { page: Page } fn go(book: &Book) { run(&book.page.head.end) }",
        "struct Book { next: Option<Box<Book>>, head: Head } fn go(book: &Book) { run(&book.head.end) }",
    ];
    let start = format!("use std::collections::HashMap; {FILL}");
    each_has((1, 0), &start, &reads);
    let clean = [
        "fn go(heads: &[Head]) { run(&heads[0].start) }",
        "fn go(heads: &[Head]) { for head in heads { run(&head.start) } }",
        "fn go(others: &[Other]) { run(&others[0].end) }",
        "fn go(heads: &[Head]) { run(heads.len()) }",
        "fn go(both: (Head, Other)) { run(&both.1.end) }",
        "fn go((_, other): (Head, Other)) { run(&other.end) }",
        "fn go(heads: &HashMap<String, Other>) { run(&heads[\"a\"].end) }",
        "fn go(page: &Page) { run(&page.head.start) }",
        "fn go(page: &Page) { run(&page.name) }",
        "struct Book { head: Head, other: Other } fn go(book: &Book) { run(&book.other.end) }",
        "struct Book { head: fn() -> Head, end: String } fn go(book: &Book) { run(&book.end) }",
    ];
    each_has((0, 0), &start, &clean);
    let fills = [
        "fn all() -> Vec<Head> { vec![Head { start: text(), end: read() }] }",
        "fn all() -> Vec<Head> { let mut all = Vec::new(); all.push(Head { start: text(), end: read() }); all }",
        "fn fill(all: &mut Vec<Head>) { all.push(Head { start: text(), end: read() }); }",
        "fn fill(all: &mut [Head]) { all[0].end = read(); }",
        "fn fill(all: &mut [Head]) { for head in all { head.end = read(); } }",
        "fn both() -> (Head, u8) { (Head { start: text(), end: read() }, 1) }",
        "fn fill(mut all: (u8, Head)) -> (u8, Head) { all.1.end = read(); all }",
        "fn new(x: &[u8]) -> nom::IResult<&[u8], Head> { Ok((x, Head { start: text(), end: read() })) }",
        "type Found = Head; fn new() -> Found { Head { start: text(), end: read() } }",
        "struct Book(u8, Option<Head>); fn new() -> Book { Book(1, Some(Head { start: text(), end: read() })) }",
        "fn page() -> Page { Page { head: Head { start: text(), end: read() }, name: text() } }",
        "fn fill(page: &mut Page) { page.head.end = read(); }",
        "impl Page { fn fill(&mut self) { self.head.end = read(); } }",
        "fn fill(all: &mut HashMap<u8, Head>) { all.insert(1, Head { start: text(), end: read() }); }",
        "fn fill(all: &mut lru::LruCache<u8, Head>) { all.push(1, Head { start: text(), end: read() }); }",
        // Nobody sees what is in this one.
        "async fn fill(all: &moka::future::Cache<u8, Head>) { all.insert(1, Head { start: text(), end: read() }).await; }",
        "async fn fill(all: &moka::future::Cache<u8, Head>) { all.get_with(1, async { Head { start: text(), end: read() } }).await; }",
        "fn main() { lib::serve(Page { head: Head { start: text(), end: read() }, name: text() }) }",
        "fn main() { lib::serve(vec![Head { start: text(), end: read() }]) }",
    ];
    each_has((1, 0), GO, &fills);
    let clean = [
        "fn both() -> (Head, String) { (Head { start: text(), end: text() }, read()) }",
        "fn page() -> Page { Page { head: Head { start: text(), end: text() }, name: read() } }",
        "fn all() -> Vec<Head> { vec![Head { start: read(), end: text() }] }",
        "fn fill(all: &mut HashMap<u8, Head>) { all.insert(1, Head { start: read(), end: text() }); }",
        "fn fill(all: &moka::sync::Cache<u8, Head>) { all.insert(1, Head { start: read(), end: text() }); }",
        "fn head() -> Result<Head, Other> { Err(Other { end: read() }) }",
        "fn head() -> lib::Head { lib::Head { start: text(), end: read() } }",
        "fn head(x: &[u8]) -> nom::IResult<&[u8], Head> { Ok((x, Head { start: read(), end: text() })) }",
        "fn head() -> Result<Head, String> { Err(read()) }",
    ];
    each_has((0, 0), GO, &clean);
}

#[test]
fn a_type_can_be_in_the_error() {
    let count = |code: &str| {
        let code = format!("{START} {GO} {code}");
        look(&taint().through_errors(), &code).routes.len()
    };
    let head = "fn new() -> Result<String, Head> { Err(Head { start: text(), end: read() }) }";
    assert_eq!(count(head), 1);
    // The data is in the error, and not in a `Head`.
    let text = "fn new() -> Result<Head, String> { Err(read()) } fn all(head: Head) { run(head) }";
    assert_eq!(count(text), 0);
}

/// Any type of a library can hold a value, also one that we do not know.
#[test]
fn a_type_can_be_in_one_of_a_library() {
    let reads = [
        "fn go(head: Ref<'_, Head>) { run(&head.end) }",
        "fn go(head: Box<Cell<Head>>) { run(&head.get().end) }",
        "fn go(head: &OnceLock<Head>) { run(&head.get().unwrap().end) }",
        "fn go(head: &LazyLock<Head>) { run(&head.end) }",
        "fn go(head: Peekable<IntoIter<Head>>) { for head in head { run(&head.end) } }",
        "fn go(head: *const Head) { run(unsafe { &(*head).end }) }",
        "fn go(head: arc_swap::ArcSwap<Head>) { run(&head.load().end) }",
        "fn go(head: triomphe::Arc<Head>) { run(&head.end) }",
        "fn go(heads: smallvec::SmallVec<[Head; 4]>) { run(&heads[0].end) }",
        "fn go(heads: im::Vector<Head>) { for head in &heads { run(&head.end) } }",
        "fn go(heads: slab::Slab<Head>) { run(&heads[0].end) }",
        "fn go(head: lib::Lock<lib::Held<Head>>) { run(&head.get().end) }",
        "fn go(mut heads: mpsc::Receiver<Head>) { while let Ok(head) = heads.recv() { run(&head.end) } }",
        "struct Book { head: OnceCell<Head> } fn go(book: &Book) { run(&book.head.get().unwrap().end) }",
        "struct Book { heads: moka::future::Cache<String, Head> } async fn go(book: &Book) { run(&book.heads.get(\"a\").await.unwrap().end) }",
        // Nobody can tell where these come from, but they still have a `Head`.
        "use lib::prelude::*; fn go(head: Shared<Head>) { run(&head.end) }",
        "use lib::prelude::*; fn go(heads: Vec<Shared<Head>>) { run(&heads[0].end) }",
        "use lib::prelude::*; struct Book { head: Shared<Head> } fn go(book: &Book) { run(&book.head.end) }",
        // This one asks a game for things that are in there.
        "use bevy::prelude::*; fn go(heads: Query<(&Head, &mut Other)>) { for (head, _) in &heads { run(&head.end) } }",
        // All maps work the same way.
        "fn go(heads: &ahash::HashMap<u8, Head>) { run(&heads.get(&1).unwrap().end) }",
        "fn go(heads: &fxhash::FxHashMap<u8, Head>) { for (_, head) in heads { run(&head.end) } }",
        "fn go(heads: im::OrdMap<u8, Head>) { run(&heads.get(&1).unwrap().end) }",
        "fn go(heads: &mut lru::LruCache<u8, Head>) { run(&heads.get(&1).unwrap().end) }",
        "fn go(heads: HashMap<u8, Head, RandomState>) { run(&heads[&1].end) }",
        "fn go(heads: &mut lru::LruCache<u8, Head>) { run(&heads.pop(&1).unwrap().end) }",
        "fn go(heads: &mut lru::LruCache<u8, Head>) { run(&heads.push(1, new()).unwrap().1.end) }",
        "async fn go(heads: moka::future::Cache<u8, Head>) { run(&heads.get_with(1, new()).await.end) }",
        "async fn go(heads: lib::Cache<Head>) { run(&heads.get().end) }",
        "fn go(heads: lib::StringHashMap<Head>) { run(&heads.get(KEY).unwrap().end) }",
        "fn go(heads: lib::Collection<Head>) { run(&heads.first().end) }",
        // Other than most senders, these also give it back.
        "fn go(head: &tokio::sync::watch::Sender<Head>) { run(&head.borrow().end) }",
        "use tokio::sync::watch; fn go(head: &watch::Sender<Head>) { run(&head.subscribe().borrow().end) }",
        "async fn go(heads: tokio::sync::broadcast::Sender<Head>) { run(&heads.subscribe().recv().await.unwrap().end) }",
        "async fn go(heads: async_broadcast::Sender<Head>) { run(&heads.new_receiver().recv().await.unwrap().end) }",
        "use lib::prelude::*; fn go(head: watch::Sender<Head>) { run(&head.borrow().end) }",
        // A database gives this one, and no visitor.
        "fn go(head: sqlx::types::Json<Head>) { run(&head.0.end) }",
        "fn go(head: lib::Valid<Head>) { run(&head.end) }",
    ];
    each_has((1, 0), FILL, &reads);
    let clean = [
        // A visitor made it.
        "fn go(head: Json<Head>) { run(&head.end) }",
        "fn go(head: &Json<Head>) { run(&head.end) }",
        "fn go(head: web::Path<Head>) { run(&head.end) }",
        "use axum::extract::*; fn go(head: Query<Head>) { run(&head.end) }",
        "fn go(head: garde_actix_web::web::Json<Head>) { run(&head.end) }",
        "fn go(head: lib::ValidatedJson<Head>) { run(&head.end) }",
        "fn go(head: lib::ValidQuery<Head>) { run(&head.end) }",
        "fn go(token: jsonwebtoken::TokenData<Head>) { run(&token.claims.end) }",
        // It only takes one, or there is none.
        "fn go(heads: &mpsc::Sender<Head>) { run(&heads.end) }",
        "use tokio::sync::mpsc::*; fn go(heads: UnboundedSender<Head>) { run(&heads.end) }",
        "fn go(read: Box<dyn Fn(&Head) -> String>) { run(&read.end) }",
        "struct Book { end: String, kind: PhantomData<Head> } fn go(book: &Book) { run(&book.kind) }",
        "fn go(name: impl From<Head>) { run(&name.end) }",
        // It only says which one it is, or where it is.
        "fn go(id: la_arena::Idx<Head>) { run(id.into_raw()) }",
        "struct Book { head: lib::Id<Head> } fn go(book: &Book) { run(&book.head.to_string()) }",
        "use bevy::prelude::*; fn go(head: Handle<Head>) { run(head.id()) }",
        "use std::mem::Discriminant; fn go(head: Discriminant<Head>) { run(head) }",
        "use mongodb::Collection; fn go(heads: &Collection<Head>) { run(heads.name()) }",
        // The key and the value of a map are apart.
        "fn go(heads: &ahash::HashMap<Head, Other>) { run(&heads.get(&key()).unwrap().end) }",
        "fn go(heads: &lru::LruCache<u8, Head>) { run(&heads.get(&1).unwrap().start) }",
        "fn go(heads: &lru::LruCache<u8, Head>) { run(&heads.peek(&1).unwrap().start) }",
        "async fn go(heads: moka::future::Cache<u8, Head>) { run(&heads.get(&1).await.unwrap().start) }",
        "fn go(heads: lib::StringHashMap<Head>) { run(&heads.get(KEY).unwrap().start) }",
    ];
    each_has((0, 0), FILL, &clean);
    let fills = [
        "fn new() -> LazyLock<Head> { LazyLock::new(|| Head { start: text(), end: read() }) }",
        "fn all() -> impl Iterator<Item = Head> { once(Head { start: text(), end: read() }) }",
        "fn new() -> impl Future<Output = Head> { async { Head { start: text(), end: read() } } }",
        "fn new() -> Pin<Box<dyn Future<Output = Result<Head, Error>>>> { Box::pin(async { Ok(Head { start: text(), end: read() }) }) }",
        "fn new() -> *mut Head { Box::into_raw(Box::new(Head { start: text(), end: read() })) }",
        "use lib::prelude::*; fn new() -> LibResult<Head> { Ok(Head { start: text(), end: read() }) }",
        // Your own code makes it.
        "fn new() -> Json<Head> { Json(Head { start: text(), end: read() }) }",
        "fn new() -> Poll<Head> { Poll::Ready(Head { start: text(), end: read() }) }",
        "fn new() -> lib::Either<Head, u8> { let head = Head { start: text(), end: read() }; lib::Either::Left(head) }",
    ];
    each_has((1, 0), GO, &fills);
    let clean = [
        "fn new() -> Json<Head> { Json(Head { start: read(), end: text() }) }",
        "fn new() -> lib::Either<Other, Head> { lib::Either::Left(Other { end: read() }) }",
        "fn new() -> impl Iterator<Item = Head> { once(Head { start: read(), end: text() }) }",
        "use lib::prelude::*; fn new() -> LibResult<Head> { Err(read()) }",
    ];
    each_has((0, 0), GO, &clean);
}

/// What gives a `Head` out of another type gives all its fields as they are, so only one of them has
/// data.
#[test]
fn each_field_counts_by_itself_in_a_type_of_a_library() {
    let codes = [
        "fn go(head: State<Head>) { run(&head.0.FIELD) }",
        "fn go(head: State<Head>) { let State(head) = head; run(&head.FIELD) }",
        "fn go(head: axum::Extension<Arc<Head>>) { run(&head.0.FIELD) }",
        "fn go(page: poem::web::Data<&Page>) { let head = &page.0.head; run(&head.FIELD) }",
        "fn go(both: State<(Head, u8)>) { run(&both.0.0.FIELD) }",
        "fn go(head: web::Data<Head>) { run(&head.get_ref().FIELD) }",
        "fn go(head: &rocket::State<Head>) { run(&head.inner().FIELD) }",
        "fn go(head: tauri::State<'_, Mutex<Head>>) { run(&head.inner().lock().unwrap().FIELD) }",
        "fn go(head: arc_swap::ArcSwap<Head>) { run(&head.load().FIELD) }",
        "fn go(head: Arc<ArcSwap<Head>>) { run(&head.load_full().FIELD) }",
        "fn go(head: tonic::Response<Head>) { run(&head.get_ref().FIELD) }",
        "fn go(head: Arc<Head>) { let head = Arc::clone(&head); run(&head.FIELD) }",
        "use std::sync::Arc; fn go(head: Arc<Head>) { run(&Arc::try_unwrap(head).unwrap().FIELD) }",
        "use std::sync::Arc; fn go(head: Arc<Head>) { run(&Arc::into_inner(head).unwrap().FIELD) }",
        "fn go(head: Box<Head>) { run(&Box::leak(head).FIELD) }",
        "fn go(head: Reverse<Head>) { run(&head.0.FIELD) }",
        "fn go(mut head: Cow<'_, Head>) { run(&head.to_mut().FIELD) }",
        "fn go(heads: Vec<Head>) { run(&heads.iter().max().unwrap().FIELD) }",
        "fn go(heads: Vec<Head>) { run(&heads.iter().find(|head| head.start == \"a\").unwrap().FIELD) }",
        "fn go(heads: VecDeque<Head>) { run(&heads.back().unwrap().FIELD) }",
        "fn go(head: &OnceLock<Head>) { run(&head.get_or_init(|| Head { start: text(), end: text() }).FIELD) }",
        "fn go(mut heads: mpsc::Receiver<Head>) { run(&heads.recv().unwrap().FIELD) }",
        "fn go(head: &tokio::sync::watch::Sender<Head>) { run(&head.subscribe().borrow().FIELD) }",
        "fn go(mut head: tokio::sync::watch::Receiver<Head>) { run(&head.borrow_and_update().FIELD) }",
        "async fn go(head: &tokio::sync::OnceCell<Head>) { run(&head.get_or_try_init(|| async { load() }).await.unwrap().FIELD) }",
        "use std::cell::LazyCell; fn go(head: LazyCell<Head>) { run(&LazyCell::force(&head).FIELD) }",
        "fn go(head: &LazyLock<Head>) { run(&LazyLock::force(head).FIELD) }",
        "use std::sync::LazyLock; fn go(head: &LazyLock<Head>) { run(&LazyLock::force(head).FIELD) }",
        "fn go(head: std::io::BufReader<Head>) { run(&head.get_ref().FIELD) }",
        "fn go(heads: &HashSet<Head>, key: Key) { run(&heads.get(&key).unwrap().FIELD) }",
        "fn go(heads: &BTreeSet<Head>, key: Key) { run(&heads.get(&key).unwrap().FIELD) }",
    ];
    for (field, count) in [("end", 1), ("start", 0)] {
        let codes = codes.map(|code| code.replace("FIELD", field));
        let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
        each_has((count, 0), FILL, &codes);
    }
    // One that we do not know can have more fields.
    let codes = [
        "fn go(mut both: lib::Two<Head, String>) { both.1 = read(); both.0 = Head::empty(); run(&both.1) }",
        "fn go(mut head: Json<Head>) { head.0.start = read(); head.0.end = text(); run(&head.start) }",
    ];
    each_has((1, 1), "", &codes);
    let codes = [
        "fn go(mut head: Json<Head>) { head.0.start = read(); head.0.end = text(); run(&head.end) }",
        "fn go(mut head: Json<Head>) { head.0.start = read(); head.start = text(); run(&head.0.start) }",
    ];
    each_has((0, 0), "", &codes);
}

#[test]
fn a_type_can_be_in_one_case_of_an_enum() {
    let reads = [
        "enum Job { Run(Head), Stop } fn go(job: Job) { if let Job::Run(head) = job { run(&head.end) } }",
        "enum Job { Run(u8, Box<Head>) } fn go(job: &Job) { match job { Job::Run(_, head) => run(&head.end) } }",
        "enum Job { Run { head: Head } } impl Job { fn go(self) { match self { Self::Run { head } => run(&head.end) } } }",
        "enum Job { Run(Head), Stop } fn go(mut jobs: Receiver<Job>) { while let Some(job) = jobs.recv() { if let Job::Run(head) = job { run(&head.end) } } }",
        "enum Job { Run(Head) } struct Mail { job: Job } fn go(mail: Mail) { let Job::Run(head) = mail.job; run(&head.end) }",
    ];
    each_has((1, 0), FILL, &reads);
    let clean = [
        "enum Job { Run(Head), Stop } fn go(job: Job) { if let Job::Run(head) = job { run(&head.start) } }",
        "enum Job { Run(Head), Say(String) } fn go(job: Job) { if let Job::Say(text) = job { run(&text) } }",
        "enum Job { Run { head: Head, end: String } } fn go(job: Job) { let Job::Run { end, .. } = job; run(&end) }",
    ];
    each_has((0, 0), FILL, &clean);
    let fills = [
        "enum Job { Run(Head), Say(String) } fn new() -> Job { Job::Run(Head { start: text(), end: read() }) }",
        "enum Job { Run(Head), Say(String) } fn send(jobs: &Sender<Job>) { jobs.send(Job::Run(Head { start: text(), end: read() })); }",
    ];
    each_has((1, 0), GO, &fills);
    let clean = ["enum Job { Run(Head), Say(String) } fn new() -> Job { Job::Say(read()) }"];
    each_has((0, 0), GO, &clean);
}

/// `count` types that hold `fields` others each, as in a syntax tree. The `end` of each has data,
/// and the `start` has none.
fn tree_of_types(count: usize, fields: usize) -> String {
    let ty = |number: usize| {
        let inner = |field: usize| (number * 7 + field * 13 + 1) % count;
        let fields = (0..fields).map(|field| format!("f{field}: Option<Box<T{}>>", inner(field)));
        let fields: Vec<String> = fields.collect();
        format!(
            "struct T{number} {{ {}, start: String, end: String }}
            fn fill{number}(t: &mut T{number}) {{ t.end = read(); }}",
            fields.join(", ")
        )
    };
    (0..count).map(ty).collect()
}

/// There are far more ways to a field than we can follow at once.
#[test]
fn types_can_hold_each_other() {
    let types = tree_of_types(30, 4);
    let codes = [
        "fn go(t: &T0) { run(&t.FIELD) }",
        "fn go(t: &T0) { run(&t.f0.as_ref().unwrap().FIELD) }",
        "fn go(t: &T0) { if let Some(t) = &t.f0 && let Some(t) = &t.f1 { run(&t.FIELD) } }",
        "fn go(all: HashMap<u8, T0>) { run(&all[&1].FIELD) }",
        "fn go(all: &[(u8, T0)]) { for (_, t) in all { run(&t.FIELD) } }",
        "fn go() { each(|t: &T0| run(&t.FIELD)) }",
        // Only the short function names the field that it reads.
        "impl T0 { fn next(&self) -> &T1 { self.f0.as_ref().unwrap() } } fn go(t: &T0) { run(&t.next().FIELD) }",
        "fn next(t: &T0) -> Option<&Box<T1>> { t.f0.as_ref() } fn go(t: &T0) { run(&next(t).unwrap().FIELD) }",
        "struct Key(String); impl From<T0> for Key { fn from(t: T0) -> Key { Key(t.FIELD) } } fn go(key: &Key) { run(&key.0) }",
        "struct Two { one: String, two: String } fn both(t: T0) -> Two { Two { one: t.FIELD, two: t.start } } fn go(two: &Two) { run(&two.one) }",
    ];
    for (field, count) in [("end", 1), ("start", 0)] {
        let codes = codes.map(|code| code.replace("FIELD", field));
        let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
        each_has((count, 0), &types, &codes);
    }
    let codes = [
        // This function does not name the fields.
        "fn go(t: &T0) { run(t) }",
        "fn go(t: &T0) { run(&t.f1) }",
        "impl T0 { fn next(&self) -> &T1 { self.one() } fn one(&self) -> &T1 { self.f0.as_ref().unwrap() } }
         fn go(t: &T0) { run(&t.next().end) }",
        "fn show<T: AsRef<T1>>(t: T) { run(&t.as_ref().end) } fn go(t: &T0) { show(t.f0.as_ref().unwrap()) }",
        "struct Outer { t: T0 } impl Deref for Outer { type Target = T0; fn deref(&self) -> &T0 { &self.t } } fn go(outer: &Outer) { run(&outer.end) }",
        "macro_rules! show { ($t:expr) => { run(&$t.end) } } fn go(t: &T0) { show!(t) }",
        // The data goes on to another field.
        "fn swap(t: &mut T0) { t.start = t.f0.take().unwrap().end; } fn go(t: &T0) { run(&t.start) }",
        // All of a field has data, and not only the `end` in there.
        "fn new() -> Other { Other { end: read() } }
         fn change(t: T0, other: Other) -> T0 { T0 { f0: other.end.parse().unwrap(), ..t } }
         fn go(t: &T0) { run(&t.f0.as_ref().unwrap().start) }",
    ];
    each_has((1, 0), &types, &codes);
}

/// With four times as many fields, there are ten times as many ways to one. So it takes about ten
/// times as long, and 35 times if a new way starts all others again.
#[test]
fn many_types_can_hold_each_other() {
    let [few, many] = [2, 8].map(|fields| {
        let types = tree_of_types(50, fields);
        project(&format!("{types} fn go(t: &T0) {{ run(&t.end) }}"))
    });
    let time = |project| work_time(|| drop(find_routes(project, &taint(), Options::default())));
    // Other programs can make one of them slow, but not each time.
    let mut best = [Duration::MAX; 2];
    let is_fine = (1..=10).any(|round| {
        best = [best[0].min(time(&few)), best[1].min(time(&many))];
        round > 2 && best[1] < best[0] * 20
    });
    assert!(is_fine, "{best:?} for 2 and 8 fields");
}

#[test]
fn a_type_can_be_a_type_parameter_of_another_one() {
    let reads = [
        "struct Slot<T> { held: T } fn go(slot: &Slot<Head>) { run(&slot.held.end) }",
        "struct Slot<T>(Arc<T>); fn go(slot: &Slot<Head>) { run(&slot.0.end) }",
        "struct Slot<'a, K, T: Clone> { key: K, all: &'a [(u8, T)] } fn go(slot: Slot<'_, u8, Head>) { run(&slot.all[0].1.end) }",
        "enum Slot<T> { Full(T), Empty } fn go(slot: Slot<Head>) { if let Slot::Full(head) = slot { run(&head.end) } }",
        "struct Slot<T> { held: T } struct Book { slot: Slot<Head> } fn go(book: &Book) { run(&book.slot.held.end) }",
        "struct Slot<T> { next: Option<Box<Slot<T>>>, held: T } fn go(slot: Slot<Slot<Head>>) { run(&slot.held.held.end) }",
        // One of your own in another one.
        "struct List<T> { all: Vec<T>, next: String } struct Reply<T> { data: List<T>, code: u8 } fn go(reply: Reply<Head>) { run(&reply.data.all[0].end) }",
        "struct List<A> { all: Vec<A>, next: String } struct Reply<B> { data: Arc<List<B>> } fn go(reply: Reply<Head>) { run(&reply.data.all[0].end) }",
        "struct Pair<A, B> { one: A, two: B } struct Both<X> { pair: Pair<u8, X> } fn go(both: &Both<Head>) { run(&both.pair.two.end) }",
        "struct Tree<T> { root: Option<Box<Node<T>>> } struct Node<T> { held: T, left: Option<Box<Node<T>>>, right: Option<Box<Node<T>>> }
         fn go(tree: &Tree<Head>) { run(&tree.root.as_ref().unwrap().held.end) }",
        // There are more of these than we look at, and the closest ones come first.
        "struct Node<T> { held: T, a: Option<Box<Node<T>>>, b: Option<Box<Node<T>>>, c: Option<Box<Node<T>>>, d: Option<Box<Node<T>>> }
         fn go(node: &Node<Head>) { run(&node.held.end) }",
    ];
    each_has((1, 0), FILL, &reads);
    let clean = [
        "struct Slot<T> { held: T } fn go(slot: &Slot<Head>) { run(&slot.held.start) }",
        "struct Slot<T> { held: T, end: String } fn go(slot: &Slot<Head>) { run(&slot.end) }",
        "struct Slot<K, T> { key: K, held: T } fn go(slot: &Slot<Head, Other>) { run(&slot.held.end) }",
        "struct Slot<T> { jobs: Sender<T> } fn go(slot: &Slot<Head>) { run(&slot.jobs.end) }",
        "struct Slot<T> { held: T, end: String } struct Book<T> { slot: Slot<T> } fn go(book: &Book<Head>) { run(&book.slot.end) }",
        "struct Pair<A, B> { one: A, two: B } struct Both<X> { pair: Pair<X, Other> } fn go(both: &Both<Head>) { run(&both.pair.two.end) }",
    ];
    each_has((0, 0), FILL, &clean);
    let fills = [
        "struct List<T> { all: Vec<T>, next: String } fn load() -> List<Head> { List { all: vec![Head { start: text(), end: read() }], next: text() } }",
        "struct List<T> { all: Vec<T>, next: String } fn load(list: &mut List<Head>) { list.all[0].end = read(); }",
        "struct List<T> { all: Vec<T> } struct Reply<T> { data: List<T> }
         fn load() -> Reply<Head> { Reply { data: List { all: vec![Head { start: text(), end: read() }] } } }",
    ];
    each_has((1, 0), GO, &fills);
    let clean = [
        "struct List<T> { all: Vec<T>, next: String } fn load() -> List<Head> { List { all: Vec::new(), next: read() } }",
    ];
    each_has((0, 0), GO, &clean);
}

/// A client leads to its answers, to a token in one of them, and from there to everything that has
/// a token.
#[test]
fn an_answer_of_a_client_is_not_the_client() {
    let client = |taint: Taint| {
        let taint = taint.source(call("lib::Client::new"));
        taint.sink(call("run").arg(0))
    };
    let count = |code: &str| {
        let code = format!("{START} {GO} use lib::{{Client, Pool}}; {code}");
        let count = |taint| look(&taint, &code).routes.len();
        let all = [client(Taint::new()).through_fields(), client(Taint::new())];
        all.map(count)
    };
    let held = [
        "fn new() -> Head { Head { start: text(), end: Client::new() } }",
        "fn new() -> Head { let end = lib::Retry::from(Client::new()); Head { start: text(), end } }",
        "fn new(more: &More) -> Head { let end = lib::wrap(Client::new(), more); Head { start: text(), end } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: lib::Retry::new(client).with(3).build() } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: lib::Retry::of(&client, client.clone()) } }",
        "fn new() -> Head { let retry = lib::RetryBuilder::new(Client::new()); let retry = retry.with(3); Head { start: text(), end: retry.finish() } }",
        // It is only borrowed, but what comes out has it or is one like it.
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.with_timeout(3) } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.with_timeout(lib::TIMEOUT) } }",
        "fn new() -> Head { let client = &Client::new(); Head { start: text(), end: client.with_timeout(3) } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.boxed() } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.get_ref() } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: lib::Retry::from(&client) } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: lib::Retry::with_client(&client, 3) } }",
        "async fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.get_connection().await.unwrap() } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.clone() } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.to_string() } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.into() } }",
        "fn new() -> Head { let clients = vec![Client::new()]; Head { start: text(), end: clients.first().unwrap() } }",
        "fn new() -> Head { let client: mongodb::Client = Client::new().into(); Head { start: text(), end: client.database(NAME) } }",
        "fn new() -> Head { let pool: lib::Pool = Client::new().into(); Head { start: text(), end: pool.get().unwrap() } }",
        // Another library has something with the same name.
        "fn new() -> Head { let all: lib::ConnectionManager = Client::new().into(); Head { start: text(), end: all.get(KEY) } }",
        // These have it, but are no client themselves.
        "fn new() -> Head { let all = tokio::sync::RwLock::new(&Client::new()); Head { start: text(), end: all.read() } }",
        "fn new() -> Head { let retry = lib::Retry::new(&Client::new()); Head { start: text(), end: retry } }",
        "fn new() -> Head { let retry = lib::Retry::new(&Client::new()); Head { start: text(), end: retry.with(3).build() } }",
        // This type can also have some text.
        "fn new() -> Head { let reply = lib::Reply::new(&Client::new()); Head { start: text(), end: reply.name() } } fn other() { lib::Reply::from(text()); }",
        // Your own function gives it back.
        "trait More { fn make(&self) -> Client; } impl More for Client { fn make(&self) -> Client { self.clone() } }
         fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.make() } }",
        "impl lib::Make for Client { fn make(self) -> Client { self } } fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.make() } }",
        "impl Maker { fn make(&self, client: &Client) -> Client { client.clone() } } fn new(maker: &M) -> Head { let client = Client::new(); Head { start: text(), end: maker.make(&client) } }",
        "fn again(client: &Client) -> Client { client.clone() } fn new() -> Head { let client = Client::new(); Head { start: text(), end: lib::apply(&client, again) } }",
    ];
    let given = "fn make(retry: lib::RetryBuilder) -> Head { Head { start: text(), end: retry.with(3).finish() } }
        fn new() -> Head { make(lib::RetryBuilder::new(Client::new())) }";
    assert_eq!(count(given), [1, 0]);
    let lent = [
        "fn new(code: Code) -> Head { let client = Client::new(); Head { start: text(), end: code.exchange(&client) } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: lib::load(&client) } }",
        "fn new() -> Head { let client = Client::new(); let end = client.fetch(URL).token(); Head { start: text(), end } }",
        // The answer of a closure, and what somebody says about a connection.
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.with_transaction(|all| all.load(Q)) } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.with_connection(|all| all.load(Q)) } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.with_transaction(all) } } fn all(all: &Client) -> String { all.load(Q) }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.check_connection() } }",
        // Something that only has a client also gives answers.
        "fn new() -> Head { let client = Client::new(); let users = lib::Users::new(&client); Head { start: text(), end: users.first().name } }",
        "fn new() -> Head { let client = &Client::new(); Head { start: text(), end: lib::Users::from(client).load() } }",
        "fn new(users: &lib::Users) -> Head { let users: &lib::Users = lib::Users::new(&Client::new()); Head { start: text(), end: lib::load(users) } }",
        // Lists and maps also have a method with this name.
        "async fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.get(URL).await.unwrap() } }",
        "async fn new() -> Head { let client = Client::new(); let end = client.next().await.unwrap(); Head { start: text(), end } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.remove(KEY).unwrap() } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.pop() } }",
        "fn new() -> Head { let agent: ureq::Agent = Client::new().into(); let end = agent.get(URL).call().unwrap().into_string(); Head { start: text(), end } }",
        "fn new() -> Head { let all: redis::aio::ConnectionManager = Client::new().into(); Head { start: text(), end: all.get(KEY) } }",
        "fn new() -> Head { let all: octocrab::Octocrab = Client::new().into(); Head { start: text(), end: all.current() } }",
        "fn new() -> Head { let all: kube::api::Api<Other> = Client::new().into(); Head { start: text(), end: all.get(KEY).name } }",
        "fn new() -> Head { let all: mongodb::sync::Database = Client::new().into(); Head { start: text(), end: all.run_command(Q) } }",
        "fn new() -> Head { let mut all: redis::Connection = Client::new().into(); let end: String = all.get(KEY).unwrap(); Head { start: text(), end } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: load(&client) } } fn load(client: &Client) -> String { lib::load(client).token }",
        "fn new() -> Head { let client = Arc::new(Client::new()); Head { start: text(), end: lib::load(&client) } }",
        "fn new(code: Code) -> Head { let client = Client::new(); Head { start: text(), end: code.exchange(&client, lib::sleep) } }",
        "fn new(code: Code) -> Head { let client = Client::new(); Head { start: text(), end: code.exchange(&client, String::from) } }",
        "fn new(pool: &Pool) -> Head { let pool: Arc<Pool> = Client::new().into(); Head { start: text(), end: lib::load(&pool) } }",
        "fn new() -> Head { let channel: tonic::transport::Channel = Client::new().into(); Head { start: text(), end: lib::load(&channel) } }",
        "trait More { fn token(&self) -> String; } impl More for Client { fn token(&self) -> String { self.send() } }
         fn new() -> Head { let client = Client::new(); Head { start: text(), end: client.token() } }",
        "impl Maker { fn make(&self, client: &Client) -> String { client.send() } } fn new(maker: &M) -> Head { let client = Client::new(); Head { start: text(), end: maker.make(&client) } }",
    ];
    for (codes, expected) in [(&held[..], [1, 0]), (&lent, [0, 0])] {
        let wrong: Vec<_> = codes.iter().map(|code| (count(code), code)).collect();
        let wrong: Vec<_> = wrong.iter().filter(|(n, _)| *n != expected).collect();
        assert!(wrong.is_empty(), "should have {expected:?}: {wrong:#?}");
    }
    let before = &format!("{GO} fn read() -> String {{ String::new() }}");
    // A text is still data if somebody only looks at it.
    let texts = [
        "fn new() -> Head { let all = read(); Head { start: text(), end: lib::decode(&all) } }",
        "fn new(all: &mut Vec<u8>) -> Head { let all: Vec<u8> = read(); Head { start: text(), end: lib::decode(&all) } }",
        // It has a client, but also gets a text.
        "fn new(client: &lib::Client) -> Head { let mut mail = lib::Mail::new(&client); mail.set_body(read()); Head { start: text(), end: mail.finish() } }",
        "fn new(client: &lib::Client) -> Head { let mut mail = lib::Mail::new(&client).unwrap(); mail.set_body(read()); Head { start: text(), end: mail.finish() } }",
        // Both the client and the question have it.
        "fn new() -> Head { let client = lib::Client::new(&read()); let path = read(); Head { start: text(), end: client.fetch(&path).text() } }",
        "fn new() -> Head { let client = lib::Client::new(&read()); let path = read(); Head { start: text(), end: lib::clean(&client, &path) } }",
        // Everybody who has the `App` can put something into its cache.
        "struct App { all: moka::sync::Cache<u8, String> } fn put(app: &App) { app.all.insert(1, read()); } fn new(app: &App) -> Head { Head { start: text(), end: app.all.get(&1).unwrap() } }",
    ];
    each_has((1, 0), before, &texts);
    each_has(
        (0, 0),
        before,
        &[
            "fn new() -> Head { let users = lib::Users::new(&lib::Client::new(&read())); Head { start: text(), end: users.first().name } }",
            "fn new() -> Head { let conn: &mut diesel::PgConnection = lib::connect(&read()); Head { start: text(), end: users.filter(a).first::<User>(conn).unwrap().name } }",
            "fn new() -> Head { let conn: &mut diesel::PgConnection = lib::connect(&read()); let all = users.load::<User>(conn).unwrap(); Head { start: text(), end: all.first().name } }",
        ],
    );
}

/// Nobody else gets what is in a map that only one function has.
#[test]
fn a_map_of_one_function_is_not_given_away() {
    each_has(
        (0, 0),
        "use std::collections::HashMap; fn go(head: &Head) { run(&head.end) }",
        &[
            "fn fill() { let mut all: HashMap<u8, Head> = HashMap::new(); all.insert(1, Head { start: text(), end: read() }); }",
        ],
    );
    each_has(
        (1, 0),
        "fn go(head: &Head) { run(&head.end) }",
        &[
            "fn fill(all: &moka::sync::Cache<u8, Head>) { all.insert(1, Head { start: text(), end: read() }); }",
        ],
    );
}

/// Only what surely does a job is asked for something else. All other types of a library can be
/// data, and a rule must not go quiet because of one that we do not know.
#[test]
fn what_comes_out_of_data_is_still_data() {
    let values = [
        ("lib::Thing", "lib::load(&v)"),
        ("lib::Thing", "v.name()"),
        ("reqwest::Response", "v.text().await.unwrap()"),
        ("reqwest::Response", "v.error_for_status().unwrap()"),
        ("actix_web::HttpRequest", "v.path().to_owned()"),
        ("axum::http::Uri", "v.host().unwrap().to_owned()"),
        ("http::HeaderMap", "lib::token(&v)"),
        ("axum::extract::Multipart", "v.next_field().await.unwrap()"),
        ("tonic::Request<Other>", "v.get_ref().end.clone()"),
        ("sqlx::postgres::PgRow", "v.try_get(\"name\").unwrap()"),
        ("tar::Entry<File>", "v.path().unwrap()"),
        ("serde_yaml::Value", "serde_yaml::to_string(&v).unwrap()"),
        ("serde_json::Value", "lib::show(&v)"),
        ("toml::Value", "lib::show(&v)"),
        ("url::Url", "v.path().to_owned()"),
        ("bytes::Bytes", "lib::decode(&v)"),
        ("smol_str::SmolStr", "lib::decode(&v)"),
        // Those with the name of something that does a job.
        ("headers::Connection", "lib::show(&v)"),
        ("trillium::Conn", "v.path().to_owned()"),
        ("Client", "lib::show(&v)"),
    ];
    let new = |(ty, end)| {
        format!(
            "async fn new() -> Head {{ let v: {ty} = read(); Head {{ start: text(), end: {end} }} }}"
        )
    };
    let codes = values.map(new);
    let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
    each_has(
        (1, 0),
        &format!("{GO} struct Client {{ name: String }}"),
        &codes,
    );
}
