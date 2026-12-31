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
        "struct Data<T> { end: T } fn go(data: Data<Head>) { run(&data.end) }",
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
        "fn main() { lib::serve(Page { head: Head { start: text(), end: read() }, name: text() }) }",
        "fn main() { lib::serve(vec![Head { start: text(), end: read() }]) }",
    ];
    each_has((1, 0), GO, &fills);
    let clean = [
        "fn both() -> (Head, String) { (Head { start: text(), end: text() }, read()) }",
        "fn page() -> Page { Page { head: Head { start: text(), end: text() }, name: read() } }",
        "fn all() -> Vec<Head> { vec![Head { start: read(), end: text() }] }",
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
    ];
    let given = "fn make(retry: lib::RetryBuilder) -> Head { Head { start: text(), end: retry.with(3).finish() } }
        fn new() -> Head { make(lib::RetryBuilder::new(Client::new())) }";
    assert_eq!(count(given), [1, 0]);
    let lent = [
        "fn new(code: Code) -> Head { let client = Client::new(); Head { start: text(), end: code.exchange(&client) } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: lib::load(&client) } }",
        "fn new() -> Head { let client = Client::new(); let end = client.fetch(URL).token(); Head { start: text(), end } }",
        "fn new() -> Head { let client = Client::new(); Head { start: text(), end: load(&client) } } fn load(client: &Client) -> String { lib::load(client).token }",
        "fn new() -> Head { let client = Arc::new(Client::new()); Head { start: text(), end: lib::load(&client) } }",
        "fn new(code: Code) -> Head { let client = Client::new(); Head { start: text(), end: code.exchange(&client, lib::sleep) } }",
        "fn new(code: Code) -> Head { let client = Client::new(); Head { start: text(), end: code.exchange(&client, String::from) } }",
    ];
    for (codes, expected) in [(&held[..], [1, 0]), (&lent, [0, 0])] {
        let wrong: Vec<_> = codes.iter().map(|code| (count(code), code)).collect();
        let wrong: Vec<_> = wrong.iter().filter(|(n, _)| *n != expected).collect();
        assert!(wrong.is_empty(), "should have {expected:?}: {wrong:#?}");
    }
    // A text is still data if somebody only looks at it.
    let texts = [
        "fn new() -> Head { let all = read(); Head { start: text(), end: lib::decode(&all) } } fn read() -> String { String::new() }",
        "fn new(all: &mut Vec<u8>) -> Head { let all: Vec<u8> = read(); Head { start: text(), end: lib::decode(&all) } }",
    ];
    each_has((1, 0), GO, &texts);
}
