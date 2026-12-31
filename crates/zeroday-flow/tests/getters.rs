//! Checks what changes if somebody writes into what a function of the project gives back.

mod support;

use support::{all_are_found, full, look, none_are_found, sql};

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
        "self.map.entry(1).or_default().put(s);",
    ];
    let found = all.map(|put| app(put, "self.map.get(&1).unwrap().show();"));
    all_are_found(&found.each_ref().map(String::as_str));
    let others = all.map(|put| app(put, ID));
    none_are_found(&others.each_ref().map(String::as_str));
}

/// What `code` does with an `o` and `p.name`. Functions of the project are in between.
fn through_functions(code: &str) -> String {
    format!(
        "use std::{{collections::{{BTreeMap, HashMap}}, sync::{{Arc, Mutex}}}}; use dashmap::DashMap;
         #[derive(Clone)] struct Row {{ id: String, other: String }}
         impl Row {{ fn set(&mut self, s: S) {{ self.id = s; }} }}
         #[derive(Clone)] struct Two {{ row: Row, db: Arc<Mutex<Row>> }}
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
        "let o = lib::make(); write(&o, p.name); sqlx::query(&o.lock().unwrap().id);",
    ];
    all_are_found(&same.map(through_functions).each_ref().map(String::as_str));
    let copies = [
        "let o: Row = load(); let mut row = lent(&o).clone(); row.id = p.name; sqlx::query(&o.id);",
        "let o: Two = load(); let mut two = o.clone(); two.row.set(p.name); sqlx::query(&o.row.id);",
        "let o: Arc<Row> = load(); let mut row = arc(&o); set(&mut row, p.name); sqlx::query(&o.id);",
        "let o: Arc<Row> = load(); let mut row = o.clone(); set(&mut row, p.name); sqlx::query(&o.id);",
        "let mut o: Arc<Row> = load(); Arc::make_mut(&mut o).id = p.name; sqlx::query(&o.other);",
        "let mut o: Arc<Row> = load(); Arc::get_mut(&mut o).unwrap().id = p.name; sqlx::query(&o.other);",
    ];
    none_are_found(&copies.map(through_functions).each_ref().map(String::as_str));
}

/// Only the field of the value changes, and not the keys.
#[test]
fn a_value_in_a_map() {
    let writes = [
        "o.get_mut(&1).unwrap().id = p.name;",
        "if let Some(row) = o.get_mut(&1) { row.set(p.name); }",
        "let row = o.get_mut(&1).unwrap(); row.id.push_str(&p.name);",
        "o.entry(load()).or_default().id = p.name;",
        "o.entry(load()).or_insert_with(make).set(p.name);",
        "for row in o.values_mut() { row.id = p.name; }",
        "same(o.get_mut(&1).unwrap()).id = p.name;",
        "o.get_mut(&1).map(|row| row.set(p.name));",
    ];
    let count = |ty: &str, write: &str, shown: &str| {
        let code = format!("let mut o: {ty} = load(); {write} sqlx::query({shown});");
        look(&sql(), &full(&through_functions(&code))).routes.len()
    };
    for map in ["HashMap<String, Row>", "BTreeMap<String, Row>"] {
        for write in writes {
            assert_eq!(count(map, write, "&o.get(&2).unwrap().id"), 1, "{write}");
            assert_eq!(count(map, write, "&o[&2].id"), 1, "{write}");
            assert_eq!(count(map, write, "&o.get(&2).unwrap().other"), 0, "{write}");
            assert_eq!(count(map, write, "o.keys().next().unwrap()"), 0, "{write}");
        }
    }
    for map in [
        "Mutex<HashMap<u8, Arc<Mutex<Row>>>>",
        "DashMap<u8, Arc<Mutex<Row>>>",
    ] {
        let lock = if map.starts_with("Mutex") {
            "o.lock().unwrap()"
        } else {
            "o"
        };
        for write in [
            "OPEN.get(&1).unwrap().lock().unwrap().id = p.name;",
            "let row = OPEN.get(&1).unwrap().clone(); write(&row, p.name);",
            "let row = OPEN.entry(1).or_default().clone(); row.lock().unwrap().set(p.name);",
        ] {
            let write = write.replace("OPEN", lock);
            let shown = |field: &str| format!("&{lock}.get(&2).unwrap().lock().unwrap().{field}");
            assert_eq!(count(map, &write, &shown("id")), 1, "{write}");
            assert_eq!(count(map, &write, &shown("other")), 0, "{write}");
        }
    }
}

/// The `row` of a `&mut App` is the one of the `App`. A clone has its own `row`.
#[test]
fn a_field_of_a_reference() {
    let app = |code: &str| {
        let ty = "#[derive(Clone)] struct App { row: Row, rows: Vec<Row>, shared: Arc<Mutex<Row>> }
             impl App { fn row(&mut self) -> &mut Row { &mut self.row } }
             struct View<'a> { app: &'a mut App }
             fn rename(row: &mut Row, s: S) { row.set(s); }";
        look(&sql(), &format!("{ty} {}", full(&through_functions(code))))
            .routes
            .len()
    };
    for write in [
        "for a in o.iter_mut() { a.row.set(p.name.clone()); }",
        "o.iter_mut().for_each(|a| a.row.set(p.name.clone()));",
        "if let Some(a) = o.first_mut() { a.row.set(p.name); }",
        "let a = &mut o[0]; a.row.set(p.name);",
        "let a = &mut o[0]; rename(&mut a.row, p.name);",
        "let a = &mut o[0]; let v = View { app: a }; v.app.row.set(p.name);",
        "o[0].row().set(p.name);",
        "o[0].row.set(p.name);",
    ] {
        let code = format!("let mut o: Vec<App> = load(); {write} sqlx::query(&o[1].row.id);");
        assert_eq!(app(&code), 1, "{write}");
    }
    for write in [
        "let mut a = o.lock().unwrap(); a.row.set(p.name); drop(a);",
        "o.lock().unwrap().row.set(p.name);",
        "let mut a = o.lock().unwrap(); a.rows[0].set(p.name); drop(a);",
        "let mut a = o.lock().unwrap(); rename(&mut a.row, p.name); drop(a);",
    ] {
        let shown = if write.contains("rows") {
            "rows[1]"
        } else {
            "row"
        };
        let code = format!(
            "let o: Mutex<App> = load(); {write} sqlx::query(&o.lock().unwrap().{shown}.id);"
        );
        assert_eq!(app(&code), 1, "{write}");
    }
    for (write, shown, count) in [
        ("a.top.set(p.name);", "o.top.id", 0),
        ("a.set_top(p.name);", "o.top.id", 0),
        ("a.rows[0].set(p.name);", "o.rows[1].id", 0),
        (
            "a.shared.lock().unwrap().set(p.name);",
            "o.shared.lock().unwrap().id",
            1,
        ),
        ("a.top.set(p.name);", "a.top.id", 1),
    ] {
        let more = "impl App { fn set_top(&mut self, s: S) { self.top.set(s); } }";
        let code =
            format!("let o: App = load(); let mut a = o.clone(); {write} sqlx::query(&{shown});");
        let code = format!("{more} {}", full(&through_functions(&code)));
        let ty =
            "#[derive(Clone)] struct App { top: Row, rows: Vec<Row>, shared: Arc<Mutex<Row>> }";
        let found = look(&sql(), &format!("{ty} {code}")).routes.len();
        assert_eq!(found, count, "{write} {shown}");
    }
}

/// The key is not a part of the value, also if somebody asks for the `value()`.
#[test]
fn the_key_of_an_item() {
    let count = |write: &str, shown: &str| {
        let code = format!(
            "let o: DashMap<String, Row> = DashMap::new(); {write} for r in o.iter() {{ sqlx::query({shown}); }}"
        );
        look(&sql(), &full(&through_functions(&code))).routes.len()
    };
    let key = "o.insert(p.name, load());";
    let value = "o.get_mut(\"a\").unwrap().id = p.name;";
    for (write, shown, routes) in [
        (key, "r.key()", 1),
        (key, "&r.value().id", 0),
        (value, "&r.value().id", 1),
        (value, "&r.value().other", 0),
        (value, "r.key()", 0),
    ] {
        assert_eq!(count(write, shown), routes, "{write} {shown}");
    }
}
