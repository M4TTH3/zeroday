//! Routes through objects, in a made-up language with classes. `support/classes.rs` says how it looks.

mod support;

use support::by_hand::lines_of_routes;
use support::classes;

/// A class that other tests use.
const USER: &str = "\
class User {
  String name;
  String title;
  void User(User this, String name) { this.name = name; }
  void rename(User this, String name) { this.name = name; }
  String name(User this) { return this.name; }
}
";

/// The lines of each route in a method, counted from its first line.
fn routes(method: &str) -> Vec<Vec<isize>> {
    let code = format!("{USER}class Page {{\n{method}}}\n");
    let before = USER.lines().count() as isize + 1;
    let mut routes = Vec::new();
    for route in lines_of_routes(classes::read(&code)) {
        let lines = route.iter().map(|&line| line as isize - before);
        routes.push(lines.filter(|&line| line > 0).collect());
    }
    routes
}

const NONE: [[isize; 0]; 0] = [];

#[test]
fn a_method_changes_its_object() {
    let code = "\
void show(User user) {
  user.rename(web::ask());
  database::run(user.name);
}
";
    assert_eq!(routes(code), [[2, 3]]);
    assert_eq!(
        routes(&code.replace("run(user.name)", "run(user.title)")),
        NONE
    );
    // Also if the object is new, or if the class has to be asked for its name.
    let new = code.replace(
        "show(User user) {",
        "show() { User user = new User::User(\"a\");",
    );
    assert_eq!(routes(&new), [[2, 3]]);
    assert_eq!(
        routes(&code.replace("user.name)", "user.name())")),
        [[2, 3]]
    );
}

#[test]
fn a_constructor_fills_a_new_object() {
    let code = "\
void show() {
  User user = new User::User(web::ask());
  database::run(user.name);
}
";
    assert_eq!(routes(code), [[2, 3]]);
    assert_eq!(
        routes(&code.replace("run(user.name)", "run(user.title)")),
        NONE
    );
}

#[test]
fn two_names_can_have_the_same_object() {
    let code = "\
void show(User user) {
  User other = user;
  other.name = web::ask();
  database::run(user.name);
}
void fill(User user, String name) { user.name = name; }
";
    assert_eq!(routes(code), [[3, 4]]);
    let by_function = code.replace("other.name = web::ask()", "Page::fill(other, web::ask())");
    assert_eq!(routes(&by_function), [[3, 6, 6, 4]]);
}

#[test]
fn a_finally_runs_on_every_way_out() {
    let code = "\
String find(String name) {
  try {
    if (text::is_known(name)) { return name; }
  } finally {
    database::close();
  }
  return \"none\";
}
void show() {
  String name = web::ask();
  database::run(Page::find(name));
}
";
    assert_eq!(routes(code), [[10, 1, 11]]);
    let inside = code.replace("database::close()", "database::run(name)");
    assert!(routes(&inside).contains(&vec![10, 11, 1, 5]));
    let overwritten = "\
void show() {
  String name = web::ask();
  try { web::log(); } finally { name = \"none\"; }
  database::run(name);
}
";
    assert_eq!(routes(overwritten), NONE);
}

#[test]
fn a_throw_ends_the_function() {
    let code = "\
void show() {
  String name = web::ask();
  if (text::is_long(name)) { throw new User::User(\"a\"); }
  if (text::is_known(name)) { name = \"none\"; throw name; }
  database::run(name);
}
";
    assert_eq!(routes(code), [[2, 5]]);
    let gone = code.replace(
        "if (text::is_known(name)) { name = \"none\"; throw name; }",
        "throw name;",
    );
    assert_eq!(routes(&gone), NONE);
}

#[test]
fn a_closure_gets_what_is_in_a_list() {
    let code = "\
void show() {
  List names = web::ask();
  names.forEach(name -> database::run(name));
}
";
    assert_eq!(routes(code), [[2, 3, 3]]);
}

#[test]
fn a_check_in_a_method_counts() {
    let code = "\
bool fits(String name) { return text::is_plain(name); }
void show() {
  String name = web::ask();
  bool fits = Page::fits(name);
  if (fits) { database::run(name); }
}
";
    assert_eq!(routes(code), NONE);
    assert_eq!(routes(&code.replace("is_plain", "is_long")), [[3, 5]]);
}
