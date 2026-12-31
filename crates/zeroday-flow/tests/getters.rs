//! Checks what changes if somebody writes into what a function of the project gives back.

mod support;

use support::{all_are_found, none_are_found};

/// A server with several parts, and functions that give them. `put` runs first, and `show` after it.
fn app(put: &str, show: &str) -> String {
    format!(
        "use std::sync::{{Arc, Mutex, MutexGuard}}; use dashmap::DashMap;
         struct Part {{ all: Mutex<String>, id: String }}
         impl Part {{
             fn put(&self, s: S) {{ self.all.lock().unwrap().push_str(&s); }}
             fn all(&self) -> MutexGuard<'_, String> {{ self.all.lock().unwrap() }}
             fn show(&self) {{ sqlx::query(&*self.all.lock().unwrap()); }}
         }}
         struct Core {{ part: Part, id: String }}
         impl Core {{ fn part(&self) -> &Part {{ &self.part }} }}
         struct App {{ part: Part, other: Part, shared: Arc<Part>, list: Vec<Arc<Part>>, map: DashMap<u8, Arc<Part>>, core: Core, id: String }}
         fn part_of(app: &App) -> &Part {{ &app.part }}
         fn part_with(part: &Part, s: S) {{ part.put(s); }}
         impl App {{
             fn part(&self) -> &Part {{ &self.part }}
             fn part_later(&self) -> &Part {{ let part = &self.part; x(); part }}
             async fn part_async(&self) -> &Part {{ &self.part }}
             fn maybe(&self) -> Option<&Part> {{ if x() {{ return None; }} Some(&self.part) }}
             fn result(&self) -> Result<&Part, E> {{ x()?; Ok(&self.part) }}
             fn either(&self) -> &Part {{ if x() {{ &self.part }} else {{ &self.other }} }}
             fn shared(&self) -> Arc<Part> {{ self.shared.clone() }}
             fn one(&self, n: usize) -> &Part {{ &self.list[n] }}
             fn core(&self) -> &Core {{ &self.core }}
             fn core_part(&self) -> &Part {{ self.core().part() }}
             fn wrapped(&self) -> Holder {{ Holder {{ part: self.shared.clone(), id: self.id.clone() }} }}
             fn part_mut(&mut self) -> &mut Part {{ &mut self.part }}
             fn id_mut(&mut self) -> &mut String {{ &mut self.id }}
             fn put(&mut self, s: S) {{ {put} }}
             fn show(&self) {{ {show} }}
         }}
         struct Holder {{ part: Arc<Part>, id: String }}
         struct Worker {{ part: Arc<Part>, id: String }}
         impl Worker {{
             fn new(part: Arc<Part>) -> Self {{ Worker {{ part, id: x() }} }}
             fn none() -> Self {{ x() }}
             fn with(mut self, part: Arc<Part>) -> Self {{ self.part = part; self }}
             fn put(&self, s: S) {{ self.part.put(s); }}
         }}
         f {{ let mut a: App = load(); a.put(p.name); a.show(); }}"
    )
}

const PART: &str = "self.part.show();";
const SHARED: &str = "self.shared.show();";
const ID: &str = "sqlx::query(&self.id);";

#[test]
fn a_write_into_a_part_changes_only_that() {
    let same = [
        ("self.part().put(s);", PART),
        ("self.part().put(s);", "self.part().show();"),
        ("self.part.put(s);", "self.part().show();"),
        ("let part = self.part(); part.put(s);", PART),
        ("self.part_later().put(s);", PART),
        ("self.part_async().await.put(s);", PART),
        ("self.maybe().unwrap().put(s);", PART),
        ("if let Some(part) = self.maybe() { part.put(s); }", PART),
        ("self.result()?.put(s);", PART),
        ("part_of(self).put(s);", PART),
        ("self.part().all().push_str(&s);", PART),
        ("*self.part().all() = s;", PART),
        ("self.part_mut().put(s);", PART),
        ("self.part_mut().all = Mutex::new(s);", PART),
        ("self.shared().put(s);", SHARED),
        ("self.shared().put(s);", "self.shared().show();"),
        (
            "let part = self.shared(); spawn(async move { part.put(s); });",
            SHARED,
        ),
        ("self.one(1).put(s);", "self.one(2).show();"),
        ("self.core().part().put(s);", "self.core.part.show();"),
        ("self.core_part().put(s);", "self.core.part.show();"),
        ("self.wrapped().part.put(s);", SHARED),
        ("let all = self.wrapped(); all.part.put(s);", SHARED),
        ("*self.id_mut() = s;", ID),
        ("self.id_mut().push_str(&s);", ID),
        ("Worker::new(self.shared.clone()).put(s);", SHARED),
        (
            "let w = Worker::new(self.shared.clone()); w.put(s);",
            SHARED,
        ),
        (
            "let w = Worker::none().with(self.shared.clone()); w.put(s);",
            SHARED,
        ),
        // It can be each of the two.
        ("self.either().put(s);", PART),
        ("self.either().put(s);", "self.other.show();"),
    ];
    let same = same.map(|(put, show)| app(put, show));
    all_are_found(&same.each_ref().map(String::as_str));
    let others = [
        ("self.part().put(s);", ID),
        ("self.part().put(s);", "self.other.show();"),
        ("self.part().put(s);", "sqlx::query(&self.part.id);"),
        ("self.part_mut().put(s);", ID),
        ("self.maybe().unwrap().put(s);", ID),
        ("self.shared().put(s);", ID),
        ("self.shared().put(s);", PART),
        ("self.one(1).put(s);", SHARED),
        ("self.core_part().put(s);", PART),
        ("self.core().part().put(s);", "sqlx::query(&self.core.id);"),
        ("self.wrapped().part.put(s);", ID),
        // The holder has a copy of the text.
        ("let mut all = self.wrapped(); all.id = s;", ID),
        ("let mut all = self.wrapped(); all.id = s;", SHARED),
        ("Worker::new(self.shared.clone()).put(s);", PART),
        ("self.either().put(s);", ID),
        ("*self.id_mut() = s;", PART),
    ];
    let others = others.map(|(put, show)| app(put, show));
    none_are_found(&others.each_ref().map(String::as_str));
}

/// If nobody can read the function, all that it gets can be in there.
#[test]
fn a_function_of_a_library_can_give_any_part() {
    let all = [
        "lib::part(self).put(s);",
        "lib::part_mut(&mut *self).name = s;",
        "let part: &mut Part = lib::part_mut(&mut *self); part.id = s;",
    ];
    let all = all.map(|put| app(put, ID));
    all_are_found(&all.each_ref().map(String::as_str));
    // Nobody knows if this one has anything of the `app`.
    let new = [
        "let part: &Part = lib::Part::new(self); part.put(s);",
        "part_with(&lib::Part::new(self), s);",
    ];
    let new = new.map(|put| app(put, ID));
    none_are_found(&new.each_ref().map(String::as_str));
}

#[test]
fn a_part_in_a_map() {
    let all = [
        "self.map.get(&1).unwrap().put(s);",
        "let part = self.map.get(&1).unwrap().clone(); part.put(s);",
        "part_with(&self.map.get(&1).unwrap(), s);",
        "for part in self.map.iter() { part.put(s.clone()); }",
        "self.map.iter().find(|part| part.is_it()).unwrap().value().put(s);",
    ];
    let found = all.map(|put| app(put, "self.map.get(&1).unwrap().show();"));
    all_are_found(&found.each_ref().map(String::as_str));
    let others = all.map(|put| app(put, ID));
    none_are_found(&others.each_ref().map(String::as_str));
}

/// What `code` does with an `o` and `p.name`. Functions of the project are in between.
fn through_functions(code: &str) -> String {
    format!(
        "use std::sync::{{Arc, Mutex}};
         #[derive(Clone)] struct Row {{ id: String, other: String }}
         impl Row {{ fn set(&mut self, s: S) {{ self.id = s; }} }}
         struct Around<T> {{ row: T }}
         impl<T> Around<T> {{ fn new(row: T) -> Self {{ Around {{ row }} }} }}
         fn same<T>(one: T) -> T {{ one }}
         fn lent(row: &Row) -> &Row {{ row }}
         fn first(all: &mut Vec<String>) -> &mut String {{ &mut all[0] }}
         fn text(one: &mut String) -> &mut String {{ one }}
         fn list(all: &mut Vec<String>) -> &mut Vec<String> {{ all }}
         fn arc(row: &Arc<Row>) -> Arc<Row> {{ row.clone() }}
         fn lock(row: &Arc<Mutex<Row>>) -> Arc<Mutex<Row>> {{ row.clone() }}
         fn set(row: &mut Arc<Row>, s: S) {{ Arc::make_mut(row).id = s; }}
         fn write(row: &Mutex<Row>, s: S) {{ row.lock().unwrap().id = s; }}
         fn change(row: &mut Row, s: S) {{ same(row).set(s); }}
         fn change_around(row: &mut Row, s: S) {{ let mut around = Around::new(row); around.row.set(s); }}
         f {{ {code} }}"
    )
}

/// One of many texts is not all of them.
#[test]
fn an_emptied_text() {
    let one = [
        "let mut o = vec![p.a, p.b]; first(&mut o).clear(); sqlx::query(&o[1]);",
        "let mut o = vec![p.a, p.b]; text(&mut o[0]).clear(); sqlx::query(&o[1]);",
    ];
    all_are_found(&one.map(through_functions).each_ref().map(String::as_str));
    let all = [
        "let mut o = vec![p.a, p.b]; list(&mut o).clear(); sqlx::query(&o[1]);",
        "let mut o = p.a; text(&mut o).clear(); sqlx::query(&o);",
    ];
    none_are_found(&all.map(through_functions).each_ref().map(String::as_str));
}

#[test]
fn a_function_that_gives_its_input_back() {
    let same = [
        "let mut o: Row = load(); change(&mut o, p.name); sqlx::query(&o.id);",
        "let mut o: Row = load(); change_around(&mut o, p.name); sqlx::query(&o.id);",
        "let mut o: Row = load(); let row = &mut o; row.set(p.name); sqlx::query(&o.id);",
        "let mut o: Arc<Row> = load(); set(&mut o, p.name); sqlx::query(&o.id);",
        "let mut o: Arc<Row> = load(); Arc::get_mut(&mut o).unwrap().id = p.name; sqlx::query(&o.id);",
        "let o: Arc<Mutex<Row>> = load(); let row = lock(&o); write(&row, p.name); sqlx::query(&o.lock().unwrap().id);",
        "let o: Arc<Mutex<Row>> = load(); lock(&o).lock().unwrap().set(p.name); sqlx::query(&o.lock().unwrap().id);",
    ];
    all_are_found(&same.map(through_functions).each_ref().map(String::as_str));
    let copies = [
        "let o: Row = load(); let mut row = lent(&o).clone(); row.id = p.name; sqlx::query(&o.id);",
        "let o: Arc<Row> = load(); let mut row = arc(&o); set(&mut row, p.name); sqlx::query(&o.id);",
        "let o: Arc<Row> = load(); let mut row = o.clone(); set(&mut row, p.name); sqlx::query(&o.id);",
        "let mut o: Arc<Row> = load(); Arc::make_mut(&mut o).id = p.name; sqlx::query(&o.other);",
        "let mut o: Arc<Row> = load(); Arc::get_mut(&mut o).unwrap().id = p.name; sqlx::query(&o.other);",
    ];
    none_are_found(&copies.map(through_functions).each_ref().map(String::as_str));
}
