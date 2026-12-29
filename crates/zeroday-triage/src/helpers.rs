//! Finds the project's own functions, macros and types that some code uses.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use zeroday_ast::{Kind, NodeId, Place, Project, Span, Targets, Tree};
use zeroday_sdk::can_be_own;

use crate::print::shown_nodes;

/// A function, macro or type of the project that the shown code uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Helper {
    /// Its name in that code, such as `is_safe` or `Name::parse`.
    pub name: String,
    pub is_type: bool,
    /// All that it can be, as far as we know.
    pub code: Vec<Place>,
    /// Whether nothing is missing in `code`. A macro can make a function that we do not see,
    /// and some names have too many meanings to list them.
    pub is_whole: bool,
}

impl Helper {
    fn of(name: impl Into<String>, is_type: bool, mut code: Vec<Place>, is_whole: bool) -> Self {
        code.sort_unstable();
        code.dedup();
        Helper {
            name: name.into(),
            is_type,
            is_whole: is_whole && !code.is_empty(),
            code,
        }
    }

    /// Adds another use of the same name. It can mean something else there.
    fn add(&mut self, other: Helper) {
        self.is_type &= other.is_type;
        self.is_whole &= other.is_whole;
        self.code.extend(other.code);
        self.code.sort_unstable();
        self.code.dedup();
    }
}

/// If a method can be more than this, nobody would read them all.
const MAX_MEANINGS: usize = 16;

/// Every helper in some code, with each name once. Leaves out those that the code shows.
/// Stops after `most`. For `is_example`, see [`crate::Case`].
pub fn helpers(project: &Project, shown: &[Place], most: usize, is_example: bool) -> Vec<Helper> {
    let span = |place: Place| project.file(place.file).tree.node(place.node).span;
    let is_shown = |code: &Place| {
        let mut shown = shown.iter();
        shown.any(|&item| item.file == code.file && span(item).contains(span(*code)))
    };
    let mut all: Vec<Helper> = Vec::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    for &item in shown {
        let uses = Uses::of(project, item, is_example);
        let nodes = shown_nodes(uses.tree, item.node);
        let found = nodes.filter_map(|node| uses.helper(node));
        for helper in found.chain(uses.in_macros()) {
            if helper.is_whole && helper.code.iter().all(is_shown) {
                continue;
            }
            match numbers.entry(helper.name.clone()) {
                Entry::Occupied(number) => all[*number.get()].add(helper),
                Entry::Vacant(_) if all.len() == most => return all,
                Entry::Vacant(number) => {
                    number.insert(all.len());
                    all.push(helper);
                }
            }
        }
    }
    all
}

/// Every function that has this name and fits.
fn any_function(project: &Project, name: &str, fits: impl Fn(Place) -> bool) -> Option<Helper> {
    let same = project.calls().with_last_name(name).iter().copied();
    let same = same.filter(|&place| fits(place)).take(MAX_MEANINGS + 1);
    let same: Vec<Place> = same.collect();
    let is_whole = same.len() <= MAX_MEANINGS;
    let code = if is_whole { same.clone() } else { Vec::new() };
    (!same.is_empty()).then(|| Helper::of(name, false, code, is_whole))
}

/// Looks up what one function or constant uses.
struct Uses<'a> {
    project: &'a Project,
    item: Place,
    is_example: bool,
    tree: &'a Tree,
    /// What the calls in functions can go to.
    targets: HashMap<NodeId, Targets>,
}

impl<'a> Uses<'a> {
    fn of(project: &'a Project, item: Place, is_example: bool) -> Self {
        let tree = &project.file(item.file).tree;
        // The calls of a function in a function are not those of the outer one.
        let functions = tree.inside(item.node);
        let functions = functions.filter(|&id| matches!(tree.kind(id), Kind::Function { .. }));
        let targets = functions.flat_map(|node| {
            let function = Place { node, ..item };
            let calls = project.calls();
            calls.targets_of(function, |call| can_be_own(project, call))
        });
        Uses {
            project,
            item,
            is_example,
            tree,
            targets: targets.map(|targets| (targets.node, targets)).collect(),
        }
    }

    fn at(&self, node: NodeId) -> Place {
        Place { node, ..self.item }
    }

    /// Whether a value or macro with this full name can be from the project.
    fn can_be_own(&self, name: &str) -> bool {
        match self.is_example {
            true => self.project.is_own(name),
            false => self.project.can_be_own(name),
        }
    }

    /// What is used right here, if it is something of the project.
    fn helper(&self, node: NodeId) -> Option<Helper> {
        match self.tree.kind(node) {
            Kind::MethodCall { method, .. } => self.method(node, self.tree.text(*method)),
            Kind::Macro { path, .. } => self.a_macro(*path),
            // In `#[instrument(skip(self))]` this is not the module.
            Kind::Path { .. } if self.tree.is_self(node) => None,
            Kind::Path { segments, .. } => match self.tree.kind(self.tree.node(node).parent?) {
                // This is the name of the macro.
                Kind::Macro { path, .. } if *path == node => None,
                Kind::Call { callee, .. } if *callee == node => {
                    self.path(self.tree.node(node).parent?, segments)
                }
                _ => self.path(node, segments),
            },
            Kind::NamedType { segments, .. } => self.path(node, segments),
            // Nobody knows which function is in a field or parameter.
            Kind::Call { callee, .. } if self.is_input(*callee) => {
                let name = self.tree.text(self.tree.kind(*callee).name()?);
                Some(Helper::of(name, false, Vec::new(), false))
            }
            _ => None,
        }
    }

    /// Whether this is a field, or a variable that is a parameter.
    fn is_input(&self, value: NodeId) -> bool {
        if matches!(self.tree.kind(value), Kind::Field { .. }) {
            return true;
        }
        let names = &self.project.file(self.item.file).names;
        names.variable(value).is_some_and(|variable| {
            let mut around = self.tree.around(names.created_at(variable));
            let start = around.find(|&id| {
                let kind = self.tree.kind(id);
                matches!(
                    kind,
                    Kind::Param { .. } | Kind::Let { .. } | Kind::Block { .. }
                )
            });
            start.is_some_and(|id| matches!(self.tree.kind(id), Kind::Param { .. }))
        })
    }

    /// The functions in macros that nobody could read. The model sees their text.
    fn in_macros(&self) -> impl Iterator<Item = Helper> {
        let file = self.project.file(self.item.file);
        let span = self.tree.node(self.item.node).span;
        let unread = file.unread.iter().map(|unread| unread.span);
        let unread = unread.filter(move |&unread| span.contains(unread));
        let tokens = unread.flat_map(|unread| self.tree.tokens(unread).windows(2));
        let calls = tokens.filter(|tokens| self.tree.text(tokens[1]) == "(");
        calls.filter_map(|tokens| any_function(self.project, self.tree.text(tokens[0]), |_| true))
    }

    fn method(&self, call: NodeId, name: &str) -> Option<Helper> {
        if let Some(helper) = self.function(call, name) {
            return Some(helper);
        }
        let project = self.project;
        let at = self.at(call);
        let calls = project.calls();
        let names = project.method_names(at);
        // The project can add a method to any type.
        let is_added = match names.is_empty() {
            true => calls.is_added(name),
            false => names.iter().any(|full| {
                let ty = full.rsplit_once("::").map_or("", |(ty, _)| ty);
                calls.is_added_to(name, ty)
            }),
        };
        if !is_added && !can_be_own(project, at) {
            return None;
        }
        if names.iter().any(|name| project.is_own(name)) && !is_added {
            // A macro makes it, or it comes from a library through a trait.
            return Some(Helper::of(name, false, Vec::new(), false));
        }
        // It can be any method with this name, also behind an `Arc` or a type parameter.
        let any = any_function(project, name, |place| project.is_method(place));
        let is_declared = || calls.is_declared(name);
        any.or_else(|| is_declared().then(|| Helper::of(name, false, Vec::new(), false)))
    }

    fn a_macro(&self, path: NodeId) -> Option<Helper> {
        let project = self.project;
        let name = self.tree.text(self.tree.kind(path).name()?);
        let names = project.full_names(self.at(path));
        // It can have another name here.
        let last = names.iter().filter_map(|name| name.rsplit("::").next());
        let code = last.chain([name]).flat_map(|name| project.macros(name));
        let code: Vec<Place> = code.copied().collect();
        let mut names = names.iter().map(|name| format!("{name}!"));
        let is_own = !code.is_empty() || names.any(|name| self.can_be_own(&name));
        is_own.then(|| Helper::of(format!("{name}!"), false, code, true))
    }

    /// A name such as `a::b`. If it is what a call calls, `node` is the call.
    fn path(&self, node: NodeId, segments: &[Span]) -> Option<Helper> {
        let mut parts = segments.iter().rev().map(|&part| self.tree.text(part));
        let last = parts.next()?;
        // It is empty in `::a`.
        let owner = parts.next().filter(|owner| !owner.is_empty());
        let full = owner.map_or_else(|| last.to_owned(), |owner| format!("{owner}::{last}"));
        let names = self.project.full_names(self.at(node));
        self.function(node, &full)
            .or_else(|| self.enum_of(&names, owner))
            .or_else(|| self.definition(node, &names, last, &full))
    }

    /// The functions that a call can go to, if there are any.
    fn function(&self, call: NodeId, name: &str) -> Option<Helper> {
        let (code, is_cut) = match self.targets.get(&call) {
            Some(targets) => (targets.functions.clone(), targets.is_cut),
            // Constants are not in the call graph.
            None => {
                let calls = self.project.calls();
                (calls.definitions(self.project, self.at(call)), false)
            }
        };
        (is_cut || !code.is_empty()).then(|| Helper::of(name, false, code, !is_cut))
    }

    /// The enum, if this is one of its cases.
    fn enum_of(&self, names: &[String], owner: Option<&str>) -> Option<Helper> {
        let project = self.project;
        let cases = names.iter().filter(|name| !project.cases(name).is_empty());
        let enums = cases.filter_map(|case| Some(case.rsplit_once("::")?.0));
        let enums: Vec<&str> = enums.collect();
        let name = owner.or_else(|| enums.first()?.rsplit("::").next())?;
        let code = enums.iter().flat_map(|name| project.defined(name));
        let code: Vec<Place> = code.copied().collect();
        (!code.is_empty()).then(|| Helper::of(name, true, code, true))
    }

    /// A type or trait, or something without code that we can see.
    fn definition(&self, node: NodeId, names: &[String], last: &str, full: &str) -> Option<Helper> {
        let project = self.project;
        let code = names.iter().flat_map(|name| project.defined(name));
        let mut code: Vec<Place> = code.copied().collect();
        if code.is_empty() {
            // A macro makes it, or it comes from a library through a type or trait.
            let is_type = matches!(self.tree.kind(node), Kind::NamedType { .. });
            // In `cfg!(windows)`, this is a setting.
            let is_setting = |id| match self.tree.kind(id) {
                Kind::Attribute { .. } => true,
                Kind::Macro { path, .. } => {
                    let name = self.tree.kind(*path).name();
                    name.is_some_and(|name| self.tree.text(name) == "cfg")
                }
                _ => false,
            };
            let is_value = !is_type && last != "_" && !self.tree.around(node).any(is_setting);
            let is_own = |name: &String| match is_value {
                true => self.can_be_own(name),
                false => project.is_own(name),
            };
            let is_own = names.iter().any(is_own);
            return is_own.then(|| Helper::of(full, is_type, code, false));
        }
        let kind = |place: &Place| project.file(place.file).tree.kind(place.node);
        // Constants are always shown.
        code.retain(|place| !matches!(kind(place), Kind::Global { .. }));
        let is_function = |place| matches!(kind(place), Kind::Function { .. });
        let has_no_body = |place| matches!(kind(place), Kind::Function { body: None, .. });
        let is_type = !code.iter().any(is_function);
        let is_whole = !code.iter().any(has_no_body);
        let name = if is_type { last } else { full };
        (!code.is_empty()).then(|| Helper::of(name, is_type, code, is_whole))
    }
}

#[cfg(test)]
mod tests {
    use zeroday_ast::Package;

    use super::*;

    fn project(code: &str) -> Project {
        let tree = zeroday_rust::read(code.to_owned());
        let package = Package {
            name: "app".into(),
            ..Package::default()
        };
        Project::new(vec![("src/lib.rs".to_owned(), tree)], vec![package])
    }

    /// The helpers in the code that `shown` names, with how many things each can be. A `+` is
    /// for more that we do not have. Types have a `:`.
    fn names_of(code: &str, shown: &[&str]) -> Vec<String> {
        let project = project(code);
        let shown = shown.iter().flat_map(|name| project.named(name));
        let helpers = helpers(&project, &shown.collect::<Vec<_>>(), 100, false);
        let show = |helper: Helper| {
            let more = if helper.is_whole { "" } else { "+" };
            let colon = if helper.is_type { ":" } else { "" };
            format!("{}{more} {colon}{}", helper.code.len(), helper.name)
        };
        helpers.into_iter().map(show).collect()
    }

    /// The helpers of the function `f`.
    fn names(code: &str) -> Vec<String> {
        names_of(code, &["f"])
    }

    #[test]
    fn functions() {
        let code = "mod a { pub fn ok() {} } struct Name; impl Name { fn parse() {} fn check(&self) {} }
            fn is_safe() {} fn other() {}
            fn f(name: Name, list: List) { is_safe(); a::ok(); Name::parse(); name.check(); list.map(other); std::fs::read(name); Some(1); }";
        assert_eq!(
            names(code),
            [
                "1 :Name",
                "1 is_safe",
                "1 a::ok",
                "1 Name::parse",
                "1 check",
                "1 other"
            ]
        );
    }

    #[test]
    fn a_method_of_an_unknown_type_can_be_all_with_its_name() {
        let code = "struct A; impl A { fn check(&self) {} } struct B; impl B { fn check(&self) {} }
            fn f((x, y): Z) { x.check(); x.clone(); x.unwrap(); x.go(); }";
        assert_eq!(names(code), ["2 check"]);
    }

    #[test]
    fn both_versions_count() {
        let code = "#[cfg(unix)] fn ok() {} #[cfg(windows)] fn ok() {} fn f() { ok(); }";
        assert_eq!(names(code), ["2 ok"]);
    }

    #[test]
    fn code_from_a_macro_is_missing() {
        let code = "macro_rules! ensure { ($x:expr) => {} } #[derive(Validate)] struct Form;
            fn f(form: Form) { ensure!(form); form.validate(); Form::default(); form.clone(); println!(\"\"); }";
        assert_eq!(
            names(code),
            ["1 :Form", "1 ensure!", "0+ validate", "0+ Form::default"]
        );
    }

    #[test]
    fn types() {
        let code = "use axum::extract::Path; struct SafeName(String); enum Kind { Good, Bad(u8) } type Text = SafeName; trait Show {} struct Page { a: u8 }
            use Kind::*; fn f(Path(name): Path<SafeName>, t: &dyn Show, k: K) -> Vec<Text> { if k == Good {} if k == Kind::Good {} match k { Kind::Bad(n) => 1 } Page { a: 1 } }";
        assert_eq!(
            names(code),
            ["1 :SafeName", "1 :Show", "1 :Text", "1 :Kind", "1 :Page"]
        );
    }

    #[test]
    fn everything_that_is_shown_counts() {
        let code = "fn a() {} fn b() {} fn c() -> u8 { 1 } const K: u8 = c(); #[check(b)]
            fn f() { fn inner() { a(); } inner(); let x = || b(); }";
        assert_eq!(names_of(code, &["f", "K"]), ["1 b", "1 a", "1 c"]);
    }

    #[test]
    fn attributes() {
        let code = "#[instrument(skip(self, user), ret)] #[crate::macros::authorize(admin)] #[derive(crate::macros::Check)]
            fn f(&self, user: User) {}";
        assert_eq!(names(code), ["0+ macros::authorize", "0+ macros::Check"]);
    }

    #[test]
    fn constants_can_call_methods() {
        let code = "struct A; impl A { fn check(&self) {} } static S: LazyLock<B> = std::sync::LazyLock::new(|| x.y.check()); fn f() { S; }";
        assert_eq!(names_of(code, &["f", "S"]), ["1 check", "0+ x"]);
    }

    #[test]
    fn test_code_that_others_call_counts() {
        let code = "#[cfg(test)] mod tests { pub fn is_safe() {} } fn f() { tests::is_safe(); }";
        assert_eq!(names(code), ["1 tests::is_safe"]);
    }

    #[test]
    fn what_is_shown_already_is_left_out() {
        let code = "const K: u8 = 1; fn g() { h(); } fn h() {} fn f() { g(); f(); K; }";
        assert_eq!(names_of(code, &["f", "g"]), ["1 h"]);
    }

    #[test]
    fn one_name_can_mean_two_functions() {
        let code = "struct A; struct B; impl A { fn new() { Self::ok(); } fn ok() {} } impl B { fn make() { Self::ok(); } fn ok() {} }";
        assert_eq!(names_of(code, &["new", "make"]), ["2 Self::ok"]);
        // One of them is shown, but it may be the other.
        let code = "struct A; struct B; impl A { fn go(&self) {} } impl B { fn go(&self) {} } fn f(x: X) { x.y.go(); }";
        let project = project(code);
        let shown = [project.named("f"), project.named("A::go")].concat();
        assert_eq!(helpers(&project, &shown, 100, false)[0].name, "go");
    }

    #[test]
    fn a_function_without_a_body_is_not_all() {
        let code = "trait Check { fn ok(); } fn f<T: Check>() { T::ok(); Check::ok(); }";
        assert_eq!(names(code), ["1 :Check", "0+ T::ok", "1+ Check::ok"]);
    }

    #[test]
    fn a_trait_has_many_versions() {
        let code = "trait Check { fn ok(&self); } struct A; struct B; impl Check for A { fn ok(&self) {} } impl Check for B { fn ok(&self) {} }
            fn f(x: &dyn Check) { x.ok(); Check::ok(x); }";
        assert_eq!(names(code), ["1 :Check", "2 ok", "2 Check::ok"]);
    }

    #[test]
    fn names_that_nobody_explains() {
        let code = "checks!(is_safe); use other::*; mod gone; use gone::is_fine; use serde::to_string;
            fn f<T: Check>(app: App, input: u8) -> bool {
                #[cfg_attr(x, y)] let _ = cfg!(windows);
                is_safe(input); is_fine(input); SafeName::new(input); T::ok(input); ALLOWED.is_in(input);
                (app.check)(input); to_string(input); String::new(); u8::max(1, 2);
            }";
        assert_eq!(
            names(code),
            [
                "0+ is_safe",
                "0+ is_fine",
                "0+ SafeName::new",
                "0+ T::ok",
                "0+ ALLOWED",
                "0+ check"
            ]
        );
    }

    #[test]
    fn an_example_can_leave_out_imports() {
        let code = "fn is_safe() {} fn f(Query(p): Query<P>) { is_safe(); lookup(p); ensure!(p); Error::Bad(p); }";
        let project = project(code);
        let helpers = helpers(&project, &project.named("f"), 100, true);
        let names = helpers.iter().map(|helper| &*helper.name);
        assert_eq!(names.collect::<Vec<_>>(), ["is_safe"]);
    }

    #[test]
    fn methods_that_the_project_adds() {
        let code = "trait Clean { fn only_name(&self) -> &str; fn file_name(&self) {} fn len(&self) {} fn done(&self); }
            impl Clean for str { fn only_name(&self) -> &str { self } fn file_name(&self) {} }
            trait Size { fn len(&self) {} } impl Size for lib::Tensor {}
            fn f(name: String, list: Vec<u8>, path: std::path::PathBuf, other: Other) {
                name.only_name(); name.file_name(); list.len(); path.file_name(); name.trim(); other.x.done();
            }";
        assert_eq!(names(code), ["1 only_name", "2 file_name", "0+ done"]);
    }

    #[test]
    fn methods_behind_something_else() {
        let code = "trait Policy { fn is_safe(&self); } struct A; impl Policy for A { fn is_safe(&self) {} }
            struct S<T> { one: std::sync::Arc<T> } impl<T: Policy> S<T> { fn f(&self) { self.one.is_safe(); } }";
        assert_eq!(names(code), ["1 is_safe"]);
        let code = "trait Policy { fn is_safe(&self) {} } impl<T: Policy> Server for T { fn f(&self) { self.is_safe(); } }";
        assert_eq!(names(code), ["1 is_safe"]);
    }

    #[test]
    fn functions_that_are_inputs() {
        let code = "fn f(is_safe: impl Fn(u8) -> bool, app: App) {
            let shown = |x| x; is_safe(1); (app.check)(1); shown(1); }";
        assert_eq!(names(code), ["0+ is_safe", "0+ check"]);
    }

    #[test]
    fn a_method_with_far_too_many_meanings() {
        let of = |count| {
            let types =
                (0..count).map(|n| format!("struct A{n}; impl A{n} {{ fn is_safe(&self) {{}} }} "));
            names(&format!(
                "{} fn f(x: X) {{ x.y.is_safe(); }}",
                types.collect::<String>()
            ))
        };
        assert_eq!(of(16), ["16 is_safe"]);
        assert_eq!(of(17), ["0+ is_safe"]);
    }

    /// The model sees the text of the macro.
    #[test]
    fn macros_that_nobody_can_read() {
        let code = "fn is_safe(x: u8) -> bool { true } fn other() {}
            fn f(x: u8) { yew::html! { <div if={is_safe(x)}> other </div> } }";
        assert_eq!(names(code), ["1 is_safe"]);
    }

    /// A function has the lower limit, so it wins.
    #[test]
    fn one_name_can_be_a_function_and_a_type() {
        let mut helper = Helper::of("A", true, Vec::new(), true);
        helper.add(Helper::of("A", false, Vec::new(), true));
        assert!(!helper.is_type);
    }

    #[test]
    fn macros_with_another_name() {
        let code = "macro_rules! nothing { ($x:expr) => {} } pub(crate) use nothing as assert; make!(ensure);
            fn f(x: u8) { assert!(x); ensure!(x); vec![x]; lib::json!(x); }";
        assert_eq!(names(code), ["1 assert!", "0+ ensure!"]);
    }

    /// The model does not see it, and it can say anything.
    #[test]
    fn documentation_is_left_out() {
        let code = "fn yes() {} fn is_safe() {} #[doc = concat!(crate::say_no!(), crate::yes())]
            fn f() { #![doc = x!(crate::yes)] is_safe(); }";
        assert_eq!(names(code), ["1 is_safe"]);
    }

    #[test]
    fn it_stops_at_some_point() {
        let code = "fn a() {} fn b() {} fn c() {} fn f() { a(); b(); a(); c(); }";
        let project = project(code);
        let count = |most| helpers(&project, &project.named("f"), most, false).len();
        assert_eq!([count(2), count(3), count(4)], [2, 3, 3]);
    }
}
