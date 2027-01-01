//! Finds the project's own functions, macros and types that some code uses.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use zeroday_ast::{
    File, Guess, Kind, Literal, MAX_TARGETS, NodeId, Place, Project, Span, Targets, Tree,
};
use zeroday_sdk::guess;

use crate::evidence::Evidence;
use crate::inputs::{Deciders, holds_function};
use crate::macros::{is_in_macro_call, macro_code, macros_for, macros_with};
use crate::print::shown_nodes;
use crate::verdict::Missing;

/// A function, macro or type of the project that the shown code uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Helper {
    /// Its name in that code, such as `is_safe` or `Name::parse`.
    pub name: String,
    pub is_type: bool,
    /// All that it can be, as far as we know.
    pub code: Vec<Place>,
    /// Why something is missing in `code`.
    pub missing: Option<Missing>,
}

impl Helper {
    fn of(
        name: impl Into<String>,
        is_type: bool,
        mut code: Vec<Place>,
        missing: Option<Missing>,
    ) -> Self {
        code.sort_unstable();
        code.dedup();
        Helper {
            name: name.into(),
            is_type,
            missing: missing.or(code.is_empty().then_some(Missing::NoCode)),
            code,
        }
    }

    /// A function that nobody can show.
    fn without_code(name: &str, why: Missing) -> Self {
        Helper::of(name, false, Vec::new(), Some(why))
    }

    /// Everything to show for it. For a type, that includes the functions that make one,
    /// because they decide what can be in it, and those that run without a sign of them.
    pub fn whole_code(&self, project: &Project) -> Vec<Place> {
        let mut code = self.code.clone();
        for &at in &self.code {
            let is_type = matches!(
                project.file(at.file).tree.kind(at.node),
                Kind::TypeDef { .. } | Kind::TypeAlias { .. }
            );
            if is_type {
                let names = project.full_names(at).into_iter();
                code.extend(names.flat_map(|name| project.hidden().functions(project, &name)));
                code.extend(macros_for(project, at));
            }
            // What the macro with a `fn $name()` gets says what this function is.
            let name = project.name_of(at).unwrap_or_default();
            if name.starts_with('$') {
                code.extend(macros_with(project, self.last_name()));
            }
        }
        // A file can be two modules, and then each has two names.
        let mut seen = HashSet::new();
        code.retain(|&place| seen.insert(place));
        code
    }

    fn last_name(&self) -> &str {
        self.name.rsplit("::").next().unwrap_or(&self.name)
    }

    /// Everything that it could be, also if that is too much to show.
    pub fn all_code(&self, project: &Project) -> Vec<Place> {
        let last = self.last_name();
        match self.missing {
            Some(Missing::TooMany) => {
                let all = project.calls().with_last_name(last).iter().copied();
                let is_test = |at: &Place| project.file(at.file).tree.is_test(at.node);
                all.filter(|at| !is_test(at)).collect()
            }
            // A macro can make it.
            Some(Missing::NoCode) => {
                let calls = macros_with(project, last.trim_end_matches('!'));
                self.whole_code(project).into_iter().chain(calls).collect()
            }
            _ => self.whole_code(project),
        }
    }

    /// Adds another use of the same name. It can mean something else there.
    fn add(&mut self, other: Helper) {
        self.is_type &= other.is_type;
        self.missing = self.missing.or(other.missing);
        self.code.extend(other.code);
        self.code.sort_unstable();
        self.code.dedup();
    }
}

/// How many helpers we ask about in one request.
pub const MAX_HELPERS: usize = 100;

/// Every helper in the code that is new, which is all in `evidence` after the first `known`
/// that are shown. Has each name once, and leaves out what is shown. Gives [`MAX_HELPERS`] and
/// one more at most. For `is_example`, see [`crate::Case`].
pub fn helpers(
    project: &Project,
    evidence: &Evidence,
    known: usize,
    is_example: bool,
) -> Vec<Helper> {
    let mut all: Vec<Helper> = Vec::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let shown = &evidence.shown;
    let nearby = evidence.nearby.iter().map(|&item| (item, &[][..], false));
    let new = shown.iter().enumerate().skip(known).map(|(number, &item)| {
        // The route starts with its last function. What comes later is there because of the
        // code before it.
        match number < evidence.route {
            true => (item, &shown[number + 1..evidence.route], true),
            false => (item, &shown[..number], false),
        }
    });
    for (item, callers, is_route) in nearby.chain(new) {
        let uses = Uses {
            callers,
            is_route,
            ..Uses::of(project, shown, item, is_example)
        };
        let nodes = shown_nodes(uses.tree, item.node);
        let found = nodes.filter_map(|node| uses.helper(node));
        for helper in found.chain(uses.in_macros()) {
            if helper.missing.is_none() && helper.code.iter().all(|&place| uses.is_shown(place)) {
                continue;
            }
            match numbers.entry(helper.name.clone()) {
                Entry::Occupied(number) => all[*number.get()].add(helper),
                Entry::Vacant(_) if all.len() > MAX_HELPERS => return all,
                Entry::Vacant(number) => {
                    number.insert(all.len());
                    all.push(helper);
                }
            }
        }
    }
    all
}

/// The trait that a method belongs to, if it is one of the project's own.
fn traits_of(project: &Project, method: Place) -> Vec<Place> {
    let File { tree, names, .. } = project.file(method.file);
    let interface = tree.around(method.node).find_map(|id| match tree.kind(id) {
        Kind::Impl { interface, .. } => Some(*interface),
        Kind::Interface { .. } => Some(Some(id)),
        _ => None,
    });
    let names = interface.flatten().map(|id| names.globals(id));
    let places = names
        .into_iter()
        .flatten()
        .flat_map(|name| project.defined(name));
    places.copied().collect()
}

/// Every function that has this name and fits.
fn any_function(project: &Project, name: &str, fits: impl Fn(Place) -> bool) -> Option<Helper> {
    let same = project.calls().with_last_name(name).iter().copied();
    let same = same.filter(|&place| fits(place)).take(MAX_TARGETS + 1);
    let same: Vec<Place> = same.collect();
    match same.len() {
        0 => None,
        1..=MAX_TARGETS => Some(Helper::of(name, false, same, None)),
        _ => Some(Helper::without_code(name, Missing::TooMany)),
    }
}

/// Looks up what one function or constant uses.
struct Uses<'a> {
    project: &'a Project,
    /// All that the model sees.
    shown: &'a [Place],
    /// The part of it that can lead to `item`.
    callers: &'a [Place],
    /// Whether `callers` are the functions that were on the route before this one.
    is_route: bool,
    item: Place,
    is_example: bool,
    tree: &'a Tree,
    /// What the calls in functions can go to.
    targets: HashMap<NodeId, Targets>,
}

impl<'a> Uses<'a> {
    fn of(project: &'a Project, shown: &'a [Place], item: Place, is_example: bool) -> Self {
        let tree = &project.file(item.file).tree;
        // The calls of a function in a function are not those of the outer one.
        let functions = tree.inside(item.node);
        let functions = functions.filter(|&id| matches!(tree.kind(id), Kind::Function { .. }));
        let targets = functions.flat_map(|node| {
            let function = Place { node, ..item };
            let calls = project.calls();
            calls.targets_of(function, |call| guess(project, call))
        });
        Uses {
            project,
            shown,
            callers: &[],
            is_route: false,
            item,
            is_example,
            tree,
            targets: targets
                .filter(|targets| !targets.functions.iter().any(|&to| project.is_constant(to)))
                .map(|targets| (targets.node, targets))
                .collect(),
        }
    }

    fn is_shown(&self, code: Place) -> bool {
        self.is_in(self.shown, code)
    }

    fn is_in(&self, items: &[Place], code: Place) -> bool {
        let span = |place: Place| self.project.file(place.file).tree.node(place.node).span;
        let mut items = items.iter();
        items.any(|&item| item.file == code.file && span(item).contains(span(code)))
    }

    fn file(&self) -> &'a File {
        self.project.file(self.item.file)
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
            Kind::Path { .. } if self.tree.is_self(node) || self.is_setting_of_macro(node) => None,
            Kind::Path { .. } if holds_function(self.project, self.at(node)) => self.input(node),
            Kind::Path { segments, .. } => match self.tree.kind(self.tree.node(node).parent?) {
                // This is the name of the macro.
                Kind::Macro { path, .. } if *path == node => None,
                Kind::Call { callee, .. } if *callee == node => {
                    self.path(self.tree.node(node).parent?, segments)
                }
                _ => self.path(node, segments),
            },
            Kind::Field { .. } if self.is_function_field(node) => self.input(node),
            Kind::NamedType { segments, .. } => self.path(node, segments),
            Kind::Call { callee, .. } => self.input(*callee),
            Kind::Literal(Literal::Text) => self.in_attribute(node),
            _ => None,
        }
    }

    /// Whether this is the `target` in `warn!(target: "app", "no")`.
    fn is_setting_of_macro(&self, path: NodeId) -> bool {
        let Some(parent) = self.tree.node(path).parent else {
            return false;
        };
        let span = self.tree.node(path).span;
        if !["logger", "name", "parent", "target"].contains(&self.tree.text(span)) {
            return false;
        }
        let end = span.end;
        let mut tokens = self.tree.tokens(self.tree.node(parent).span).iter();
        matches!(self.tree.kind(parent), Kind::Macro { .. })
            && tokens
                .find(|token| token.start >= end)
                .is_some_and(|&next| self.tree.text(next) == ":")
    }

    /// Whether a field holds a function, as far as its name and its type say.
    fn is_function_field(&self, field: NodeId) -> bool {
        let hidden = self.project.hidden();
        let is_function =
            |word: &str| hidden.is_function_type(word.rsplit("::").next().unwrap_or(word));
        let name = self.tree.kind(field).name();
        name.is_some_and(|name| is_function(self.tree.text(name)))
            && self.project.type_of(self.at(field)).is_none_or(|ty| {
                ty.with_parts()
                    .any(|part| !part.is_known() || is_function(&part.name))
            })
    }

    /// A function in a variable or field. For a parameter, those who call this function say
    /// what it is. If the model sees the one that leads here, that is enough.
    fn input(&self, value: NodeId) -> Option<Helper> {
        let name = self.tree.text(self.tree.kind(value).name()?);
        let is_value = self.file().names.variable(value).is_some();
        if !is_value && !matches!(self.tree.kind(value), Kind::Field { .. }) {
            return None;
        }
        let deciders = Deciders::of(self.project, self.at(value))?;
        let is_caller = |place| self.is_in(self.callers, place);
        let is_known = deciders.is_known(is_caller, self.is_route);
        (!is_known).then(|| Helper::of(name, false, deciders.code, deciders.missing))
    }

    /// A function in a text, as in `#[serde(deserialize_with = "is_safe")]`. For
    /// `with = "names"` it is a function in that module.
    fn in_attribute(&self, text: NodeId) -> Option<Helper> {
        let is_attribute = |id| matches!(self.tree.kind(id), Kind::Attribute { .. });
        if !self.tree.around(text).any(is_attribute) {
            return None;
        }
        let name = self.tree.text(self.tree.node(text).span).trim_matches('"');
        let last = name.rsplit("::").next()?;
        let project = self.project;
        let is_in_module = |place| {
            let names = project.full_names(place);
            names.iter().any(|full| {
                let module = full.strip_suffix("::deserialize");
                module.is_some_and(|module| module.rsplit("::").next() == Some(last))
            })
        };
        let found = any_function(project, last, |place| !project.is_method(place))
            .or_else(|| any_function(project, "deserialize", is_in_module))?;
        Some(Helper {
            name: name.to_owned(),
            ..found
        })
    }

    /// The functions in macros that nobody could read. The model sees their text.
    fn in_macros(&self) -> impl Iterator<Item = Helper> {
        let span = self.tree.node(self.item.node).span;
        let unread = self.file().unread.iter().map(|unread| unread.span);
        let unread = unread.filter(move |&unread| span.contains(unread));
        let tokens = unread.flat_map(|unread| self.tree.tokens(unread).windows(2));
        let calls = tokens.filter(|tokens| self.tree.text(tokens[1]) == "(");
        calls.filter_map(|tokens| any_function(self.project, self.tree.text(tokens[0]), |_| true))
    }

    fn method(&self, call: NodeId, name: &str) -> Option<Helper> {
        if let Some(helper) = self.function(call, name) {
            return Some(self.with_macros(helper, call));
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
        let guess = guess(project, at);
        if !is_added && guess == Guess::Nothing {
            return None;
        }
        if names.iter().any(|name| project.is_own(name)) && !is_added {
            // A macro makes it, or it comes from a library through a trait.
            return Some(Helper::without_code(name, Missing::NoCode));
        }
        // It can be any method with this name, also behind an `Arc` or a type parameter.
        let is_one = |place| match guess {
            Guess::Added(_) | Guess::Builder(_) => calls.is_among(&guess, place),
            _ => project.is_method(place),
        };
        let any = any_function(project, name, is_one);
        let any = any.map(|helper| self.with_macros(helper, call));
        let is_declared = || calls.is_declared(name);
        any.or_else(|| is_declared().then(|| Helper::without_code(name, Missing::NoCode)))
    }

    fn a_macro(&self, path: NodeId) -> Option<Helper> {
        let name = self.tree.text(self.tree.kind(path).name()?);
        let code = macro_code(self.project, self.at(path));
        let names = self.project.full_names(self.at(path));
        let mut names = names.iter().map(|name| format!("{name}!"));
        let is_own = !code.is_empty() || names.any(|name| self.can_be_own(&name));
        let missing = is_in_macro_call(self.project, name).then_some(Missing::NoCode);
        is_own.then(|| Helper::of(format!("{name}!"), false, code, missing))
    }

    /// A name such as `a::b`. If it is what a call calls, `node` is the call.
    fn path(&self, node: NodeId, segments: &[Span]) -> Option<Helper> {
        let mut parts = segments.iter().rev().map(|&part| self.tree.text(part));
        // `$name` in a macro is what the call of the macro says.
        let last = parts.next().filter(|last| !last.starts_with('$'))?;
        // It is empty in `::a`.
        let owner = parts.next().filter(|owner| !owner.is_empty());
        let full = owner.map_or_else(|| last.to_owned(), |owner| format!("{owner}::{last}"));
        let names = self.project.full_names(self.at(node));
        // A function can have the same name as a type.
        let is_type = matches!(self.tree.kind(node), Kind::NamedType { .. });
        let function = (!is_type).then(|| self.function(node, &full)).flatten();
        function
            .map(|helper| self.with_macros(helper, node))
            .or_else(|| self.enum_of(&names, owner))
            .or_else(|| self.definition(node, &names, last, &full))
    }

    /// The types that a method can belong to, or none if one is not known.
    fn types_with(&self, call: NodeId) -> Vec<Place> {
        let project = self.project;
        let is_type = |at: &Place| {
            let kind = project.file(at.file).tree.kind(at.node);
            matches!(kind, Kind::TypeDef { .. })
        };
        let mut all = Vec::new();
        for name in project.full_names(self.at(call)) {
            let owner = name.rsplit_once("::").map_or("", |(owner, _)| owner);
            let types = project.defined(owner).iter().copied().filter(is_type);
            let before = all.len();
            all.extend(types);
            if all.len() == before {
                return Vec::new();
            }
        }
        all
    }

    /// Whether these types have a method once, so that no macro can write another one. A type
    /// can have a second one for `Id<Admin>`, for another system, or if this one is in a trait.
    fn has_once(&self, types: &[Place], code: &[Place]) -> bool {
        let project = self.project;
        let [ty] = types else {
            return false;
        };
        let is_simple = project.file(ty.file).tree.generics(ty.node).is_empty();
        let is_alone = |&at: &Place| {
            let tree = &project.file(at.file).tree;
            let mut around = tree.around(at.node).map(|id| tree.kind(id));
            project.is_always_there(at)
                && around.any(|kind| {
                    matches!(
                        kind,
                        Kind::Impl {
                            interface: None,
                            ..
                        }
                    )
                })
        };
        is_simple && project.is_always_there(*ty) && code.iter().all(is_alone)
    }

    /// Macros can write another version of a function. It is missing if we cannot see theirs.
    fn with_macros(&self, mut helper: Helper, call: NodeId) -> Helper {
        let project = self.project;
        let tree = |at: Place| &project.file(at.file).tree;
        let types = self.types_with(call);
        let mut is_hidden = false;
        if !self.has_once(&types, &helper.code) {
            let mut names = helper.code.iter().filter_map(|&at| project.name_of(at));
            is_hidden = names.any(|name| is_in_macro_call(project, name));
        }
        // Another type can have the same trait, if we do not know the type.
        if types.is_empty() {
            let traits = helper.code.iter().flat_map(|&at| traits_of(project, at));
            let traits: HashSet<Place> = traits.collect();
            for owner in traits {
                helper.code.extend(macros_for(project, owner));
                let name = project.name_of(owner).unwrap_or_default();
                let mut others = project.hidden().outside_functions(name).iter();
                is_hidden |=
                    others.any(|&at| matches!(tree(at).kind(at.node), Kind::Attribute { .. }));
            }
        }
        let missing = helper.missing.or(is_hidden.then_some(Missing::NoCode));
        Helper::of(helper.name, helper.is_type, helper.code, missing)
    }

    /// The functions that a call can go to, if there are any.
    fn function(&self, call: NodeId, name: &str) -> Option<Helper> {
        let (code, is_cut) = match self.targets.get(&call) {
            Some(targets) => (targets.functions.clone(), targets.is_cut),
            // The value of a constant is no call, and it is shown in another way.
            None => {
                let calls = self.project.calls();
                (calls.named_targets(self.project, self.at(call)), false)
            }
        };
        let missing = is_cut.then_some(Missing::TooMany);
        (is_cut || !code.is_empty()).then(|| Helper::of(name, false, code, missing))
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
        (!code.is_empty()).then(|| Helper::of(name, true, code, None))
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
            return is_own.then(|| Helper::of(full, is_type, code, None));
        }
        let kind = |place: &Place| project.file(place.file).tree.kind(place.node);
        // Constants are always shown.
        code.retain(|place| !matches!(kind(place), Kind::Global { .. }));
        let is_function = |place: &Place| matches!(kind(place), Kind::Function { .. });
        if matches!(self.tree.kind(node), Kind::NamedType { .. }) {
            code.retain(|place| !is_function(place));
        }
        let has_no_body = |place| matches!(kind(place), Kind::Function { body: None, .. });
        let is_type = !code.iter().any(is_function);
        let missing = code.iter().any(has_no_body).then_some(Missing::NoCode);
        let name = if is_type { last } else { full };
        (!code.is_empty()).then(|| Helper::of(name, is_type, code, missing))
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
        Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            vec![package],
            zeroday_libraries::known(),
        )
    }

    /// A route through these functions, the last one first.
    fn seen(shown: Vec<Place>) -> Evidence {
        Evidence {
            route: shown.len(),
            shown,
            ..Evidence::of([])
        }
    }

    /// The helpers in the code that `shown` names, with how many things each can be. A `+` is
    /// for more that we do not have. Types have a `:`.
    fn names_of(code: &str, shown: &[&str]) -> Vec<String> {
        let project = project(code);
        let shown = shown.iter().flat_map(|name| project.named(name));
        let helpers = helpers(&project, &seen(shown.collect()), 0, false);
        let show = |helper: Helper| {
            let more = if helper.missing.is_none() { "" } else { "+" };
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
        assert_eq!(
            helpers(&project, &seen(shown.to_vec()), 0, false)[0].name,
            "go"
        );
    }

    #[test]
    fn a_function_without_a_body_is_not_all() {
        let code = "trait Check { fn ok(); } fn f<T: Check>() { T::ok(); Check::ok(); }";
        assert_eq!(names(code), ["1 :Check", "1+ T::ok", "1+ Check::ok"]);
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
        let helpers = helpers(&project, &seen(project.named("f")), 0, true);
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

    /// Nobody can add a method of your own `Job` to a type of others.
    #[test]
    fn methods_that_the_project_adds_to_a_type_of_others() {
        let with = |ty: &str, value: &str| {
            format!(
                "trait Send {{ fn go(&self); }} impl Send for {ty} {{ fn go(&self) {{}} }} struct Job; impl Job {{ fn go(&self) {{}} }}
                fn f() {{ let c = {value}; c.go(); }}"
            )
        };
        let builder = "reqwest::Client::builder()";
        assert_eq!(names(&with("reqwest::ClientBuilder", builder)), ["1 go"]);
        let all = with("T", builder).replace("impl Send", "impl<T: Clone> Send");
        assert_eq!(names(&all), ["1 go"]);
        // A builder is no `Vec`, so this is a method of the library.
        assert!(names(&with("Vec<Job>", builder)).is_empty());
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
        let code = "fn f(is_safe: impl Fn(u8) -> bool, app: App, list: Vec<u8>) {
            let shown = |x| x; let mut other = shown; is_safe(1); (app.check)(1); shown(1); other(1); list.map(|one| one(1)); }";
        let expected = ["0+ is_safe", "0+ check", "0+ other", "0+ one"];
        assert_eq!(names(code), expected);
    }

    /// Whoever calls the function says what they are.
    #[test]
    fn functions_that_are_parameters() {
        let code = "struct A; impl A { fn read(&self, n: u8, is_safe: impl Fn(u8) -> bool) { is_safe(n); } }
            fn pass(a: A, is_ok: impl Fn(u8) -> bool) { a.read(1, is_ok); }
            fn one(a: A) { pass(a, |_| true); } fn two(a: A) { a.read(2, is_two); } fn is_two(n: u8) -> bool { true }
            fn nobody(check: impl Fn(u8)) { check(1); } fn again(check: impl Fn(u8)) { check(1); again(check); }";
        assert_eq!(names_of(code, &["A::read"]), ["3 is_safe"]);
        // The way here goes through `pass`, and `one` says what it is.
        let route = ["A::read", "pass"];
        assert_eq!(names_of(code, &route), ["3 is_safe", "1 :A", "1 is_ok"]);
        let route = ["A::read", "pass", "one"];
        assert_eq!(names_of(code, &route), ["1 :A"]);
        assert_eq!(names_of(code, &["A::read", "two"]), ["1 :A", "1 is_two"]);
        assert_eq!(names_of(code, &["nobody"]), ["0+ check"]);
        let mutable = code.replace("is_safe: impl Fn", "mut is_safe: impl FnMut");
        assert_eq!(names_of(&mutable, &["A::read"]), ["3 is_safe"]);
        assert_eq!(names_of(code, &["again"]), ["1+ check"]);
        // This is a library, and those who use it say it.
        let public = code.replace("fn nobody", "pub fn nobody");
        assert!(names_of(&public, &["nobody"]).is_empty());
        let public = code.replace("fn again", "pub(crate) fn again");
        assert_eq!(names_of(&public, &["again"]), ["1+ check"]);
        let used = format!("{public} static X: Y = again;").replace("pub(crate)", "pub");
        assert_eq!(names_of(&used, &["again"]), ["1+ check"]);
        let test = "#[cfg(test)] mod tests { fn t() { crate::nobody(|_| {}); } }";
        assert_eq!(
            names_of(&format!("{code} {test}"), &["nobody"]),
            ["0+ check"]
        );
    }

    /// `pass` has it in a form that is not simply its name.
    #[test]
    fn parameters_in_other_values() {
        for (given, expected) in [
            ("&is_ok", "2"),
            ("is_ok.clone()", "2"),
            ("Box::new(is_ok)", "2"),
            ("Checks { is_ok }", "2"),
            ("{ let check = &is_ok; check }", "2"),
            ("{ let Some(check) = is_ok else { return }; check }", "2"),
            ("if let Some(check) = is_ok { check } else { no }", "2"),
            ("match is_ok { Some((_, check)) => check, None => no }", "2"),
            ("{ for check in is_ok { read(1, check); } no }", "2"),
            ("is_ok.map(|check| check)", "2"),
            ("{ is_ok.map(|check| read(1, check)); no }", "2"),
            ("{ is_ok.one(|check| read(1, check)); no }", "2+"),
            ("{ one(|check| read(1, check)); no }", "1+"),
            ("|n| is_ok(n)", "1"),
            ("is_two", "1"),
            ("app.check", "1+"),
            ("all[0]", "2"),
        ] {
            let code = format!(
                "fn read(n: u8, is_safe: C) {{ is_safe(n); }}
                fn pass(is_ok: F, app: App, all: List) {{ let n = 1; read(n, {given}); }}
                fn one() {{ pass(|_| true, app(), all()); }}"
            );
            assert_eq!(
                names_of(&code, &["read"]),
                [format!("{expected} is_safe")],
                "{given}"
            );
        }
    }

    /// It gives the function to somebody else, who calls it.
    #[test]
    fn functions_that_are_only_passed_on() {
        for (signature, expected) in [
            ("fn f(text: &str, is_ok: fn(char) -> bool)", true),
            ("fn f(text: &str, is_ok: impl Fn(char) -> bool)", true),
            ("fn f<F: Fn(char) -> bool>(text: &str, is_ok: F)", true),
            (
                "fn f<F>(text: &str, is_ok: F) where F: FnMut(char) -> bool",
                true,
            ),
            ("fn f<F: Pattern>(text: &str, is_ok: F)", false),
            ("fn f(text: &str, is_ok: char)", false),
            (
                "fn f<R: Read, F: Fn(R)>(text: &str, is_ok: R, one: F)",
                false,
            ),
            (
                "fn f<R, F>(text: &str, is_ok: F, one: R) where R: Read, F: Fn(R)",
                true,
            ),
            ("fn f<F: Into<A, B> + Fn(char)>(text: &str, is_ok: F)", true),
            (
                "type Check = Box<dyn Fn(char) -> bool>; type Ok = Check; fn f(text: &str, is_ok: Ok)",
                true,
            ),
            (
                "trait Check: Fn(char) -> bool {} fn f(text: &str, is_ok: impl Check)",
                true,
            ),
            (
                "trait Check: Fn(char) -> bool {} fn f<F: Check>(text: &str, is_ok: F)",
                true,
            ),
            (
                "trait Check { fn ok(is_it: fn()); } fn f(text: &str, is_ok: impl Check)",
                false,
            ),
        ] {
            let mut names = names(&format!("{signature} {{ text.chars().all(is_ok); }}"));
            names.retain(|name| !name.contains(':'));
            let expected = if expected { vec!["0+ is_ok"] } else { vec![] };
            assert_eq!(names, expected, "{signature}");
        }
    }

    #[test]
    fn functions_in_a_field() {
        for (field, value, expected) in [
            ("is_ok: fn(char) -> bool", "app.is_ok", true),
            ("is_ok: fn(char) -> bool", "x().is_ok", true),
            ("is_ok: Vec<Box<dyn Fn(char)>>", "app.is_ok", true),
            ("is_ok: char", "app.is_ok", false),
            // Another type has such a field.
            (
                "is_ok: char } struct Other { is_ok: fn()",
                "app.is_ok",
                false,
            ),
        ] {
            let code = format!("struct App {{ {field} }} fn f(app: App) {{ all({value}); }}");
            let is_there = names(&code).contains(&"0+ is_ok".to_owned());
            assert_eq!(is_there, expected, "{field} {value}");
        }
    }

    /// Too many functions could decide, so the model gets none of them.
    #[test]
    fn parameters_with_too_many_callers() {
        for (count, names) in [(16, ["16 is_safe"]), (17, ["17+ is_safe"])] {
            let callers = (0..count).map(|n| format!("fn c{n}() {{ read(|_| {n}); }} "));
            let callers: String = callers.collect();
            let code = format!("fn read(is_safe: C) {{ is_safe(1); }} {callers}");
            assert_eq!(names_of(&code, &["read"]), names);
        }
        let same =
            (0..17).map(|n| format!("mod m{n} {{ fn read(is_safe: C) {{ is_safe(1); }} }} "));
        let code = same.collect::<String>() + "fn one() { m0::read(|_| true); }";
        assert_eq!(names_of(&code, &["m0::read"]), ["1+ is_safe"]);
    }

    /// The call that counts may be in code that is not in the call graph.
    #[test]
    fn parameters_that_somebody_else_fills_in() {
        for (others, expected) in [
            ("static GO: Handler = read;", "0+ is_safe"),
            ("const ALL: &[H] = &[(\"/\", read, yes)];", "0+ is_safe"),
            ("fn app() { go!(read => yes) }", "1+ is_safe"),
            (
                "macro_rules! go { ($x:expr) => { read($x, yes) } }",
                "0+ is_safe",
            ),
            ("fn app() { let go = read; go(1, yes); }", "1+ is_safe"),
            (
                "fn app(x: X) { read(1, no); routes.add(read); }",
                "1+ is_safe",
            ),
            (
                "fn app() { read(1, yes) } fn b() { read(2, no) }",
                "2 is_safe",
            ),
            (
                "static GO: Handler = read; fn b() { read(2, no) }",
                "1+ is_safe",
            ),
            (
                "mod a { const GO: H = super::read; } fn b() { read(2, no) }",
                "1+ is_safe",
            ),
            (
                "fn app(x: X) { read(1, x.check); } fn b() { read(2, no) }",
                "2+ is_safe",
            ),
        ] {
            // It also calls itself with a good one.
            let code = format!(
                "fn read(n: u8, is_safe: C) {{ if n > 9 {{ read(1, no) }} is_safe(n); }}
                fn yes(n: u8) -> bool {{ true }} fn no(n: u8) -> bool {{ false }} {others}"
            );
            let names = names_of(&code, &["read"]);
            let count = usize::from(expected.starts_with(char::is_numeric)) + 1;
            assert_eq!(names.len(), count, "{others} {names:?}");
            // The first is the function itself, which calls itself.
            let (own, rest) = (expected[..1].parse::<u8>().unwrap() + 1, &expected[1..]);
            assert_eq!(names[1], format!("{own}{rest}"), "{others}");
        }
        let code = "struct A; impl A { fn read(&self, is_safe: C) { is_safe(1); } } fn b(a: A) { a.read(no); }";
        assert_eq!(names_of(code, &["A::read"]), ["1 is_safe"]);
        let used = format!("{code} const GO: X = go!(a.read);");
        assert_eq!(names_of(&used, &["A::read"]), ["1+ is_safe"]);
        // The way here goes through `app`, but nobody knows what is in the field.
        let code = "fn read(is_safe: C) { is_safe(1); } fn app(x: X) { read(x.check); } fn b() { read(no); }";
        assert_eq!(names_of(code, &["read", "app"]), ["2+ is_safe"]);
        assert_eq!(names_of(code, &["read", "b"]), ["0+ no"]);
        // This is another function with the same name.
        let code = "fn read(n: u8, is_safe: C) { is_safe(n); } fn b() { read(2, no) } const N: u8 = file.read(); mod a { const M: X = x!(fn read()); }";
        assert_eq!(names_of(code, &["read"]), ["1 is_safe"]);
    }

    /// A macro could write another version that nobody sees.
    #[test]
    fn functions_that_a_macro_can_make_too() {
        for (others, expected) in [
            ("make!(is_good);", "1+ is_good"),
            (
                "macro_rules! make { ($x:ident) => {} } make!(is_good);",
                "1+ is_good",
            ),
            ("make! { fn is_good() {} }", "1+ is_good"),
            ("make!(let x = is_good(1), A::is_good);", "1 is_good"),
            ("fn g() { make!(is_good); }", "1 is_good"),
            ("impl Check for B {}", "1 is_good"),
            ("#[derive(Debug, Check)] struct B;", "1+ is_good"),
            (
                "macro_rules! make { ($x:ty) => { impl Check for $x {} } }",
                "2 is_good",
            ),
        ] {
            let code = format!("trait Check {{ fn is_good(&self); }} struct A; impl Check for A {{ fn is_good(&self) {{}} }}
                {others} fn f(x: X) {{ x.y.is_good(); }} fn h(a: A) {{ a.is_good(); }}");
            assert_eq!(names(&code), [expected], "{others}");
        }
        // A known type has only one, whatever a macro does with this name.
        let code =
            "struct A; impl A { fn is_good(&self) {} } make!(is_good); fn f(a: A) { a.is_good(); }";
        assert_eq!(names(code), ["1 :A", "1 is_good"]);
        // Here it can have another one.
        for (before, after) in [
            ("fn is_good", "#[cfg(unix)] fn is_good"),
            ("impl A", "impl Good for A"),
            ("struct A", "struct A<T>"),
            ("struct A", "#[cfg(unix)] struct A"),
            ("struct A;", "struct A; #[cfg(windows)] struct A;"),
        ] {
            let other = names(&code.replace(before, after));
            assert!(
                other.contains(&"1+ is_good".to_owned()),
                "{after} {other:?}"
            );
        }
        // Here it is clear which one is meant.
        let code =
            "trait Check { fn is_good(&self); } struct A; impl Check for A { fn is_good(&self) {} }
            #[derive(Check)] struct B; fn f(a: A) { a.is_good(); }";
        assert_eq!(names(code), ["1 :A", "1 is_good"]);
        let code = "macro_rules! ensure { () => {} } ensure!(); fn f() { ensure!(); }";
        assert_eq!(names(code), ["1 ensure!"]);
        assert_eq!(names(&format!("{code} make!(ensure);")), ["1+ ensure!"]);
    }

    #[test]
    fn functions_in_a_text() {
        let code = "struct Name { #[serde(deserialize_with = \"checks::parse\", rename = \"id\")] a: u8, #[serde(with = \"other\")] b: u8, #[doc = \"parse\"] c: u8 }
            mod checks { pub fn parse() {} } mod other { pub fn deserialize() {} } struct X; impl X { fn id(&self) {} }
            fn f() { x(\"parse\"); }";
        let expected = ["1 checks::parse", "1 other"];
        assert_eq!(names_of(code, &["Name"]), expected);
        assert_eq!(names(code), ["0+ x"]);
    }

    /// One of them can be missing.
    #[test]
    fn two_uses_of_one_name() {
        let mut helper = Helper::of("a", false, vec![], None);
        helper.missing = None;
        helper.add(Helper::without_code("a", Missing::TooMuch));
        assert_eq!(helper.missing, Some(Missing::TooMuch));
    }

    /// Everything that runs because of a type, by the first line that shows it.
    #[test]
    fn a_type_has_hidden_functions() {
        for (code, count) in [
            // It makes one.
            ("fn Name(a: u8) -> Name { Name { a } }", 1),
            ("fn make() -> Name { x() }", 0),
            (
                "type Made = Result<Name, E>; type Again = Made; impl Name { fn parse() -> Again { x() } }",
                1,
            ),
            ("impl Name { fn count() -> u8 { 1 } }", 0),
            (
                "impl Show for Name { type Output = u8; fn count() -> Self::Output { 1 } }",
                1,
            ),
            (
                "impl ToName for str { fn to_name(&self) -> X { Name { a: 1 } } }",
                1,
            ),
            ("mod a { impl X { fn b() { super::Name { a: 1 }; } } }", 1),
            ("fn g(Name { a }: Name) {}", 0),
            (
                "#[cfg(test)] mod tests { fn t() { super::Name { a: 1 } } }",
                0,
            ),
            // It changes one.
            ("impl Name { fn set(&mut self) { self.a.push(1); } }", 1),
            ("impl Name { fn set<'a>(&'a mut self) {} }", 1),
            ("impl Name { fn get(&self) {} fn take(mut self) {} }", 0),
            // Rust calls it without its name.
            (
                "impl AsRef<Path> for Name { fn as_ref(&self) -> &Path { x() } }",
                1,
            ),
            (
                "impl std::cmp::PartialEq<str> for Name { fn eq(&self, other: &str) -> bool { true } }",
                1,
            ),
            (
                "impl std::borrow::Borrow<str> for Name { fn borrow(&self) -> &str { x() } }",
                1,
            ),
            (
                "impl std::ops::Deref for Name { fn deref(&self) -> &str { x() } }",
                1,
            ),
            (
                "impl IntoIterator for Name { fn into_iter(self) -> X { x() } }",
                1,
            ),
            ("impl Iterator for Name { fn next(&self) -> X { x() } }", 1),
            (
                "impl std::hash::Hash for Name { fn hash(&self) { x() } }",
                1,
            ),
            (
                "impl std::fmt::Display for Name { fn fmt(&self, f: &mut F) -> R { x() } }",
                1,
            ),
            (
                "impl std::fmt::Debug for Name { fn fmt(&self, f: &mut F) -> R { x() } }",
                0,
            ),
            (
                "impl From<Name> for String { fn from(name: X) -> String { x() } }",
                1,
            ),
            (
                "impl PartialEq<Name> for str { fn eq(&self, other: &X) -> bool { true } }",
                1,
            ),
            ("impl Show<Name> for str { fn show(&self) {} }", 0),
            // A macro writes it. The call of the macro counts too.
            (
                "macro_rules! parse { ($t:ident) => { impl Parse for $t {} } } parse!(Name);",
                2,
            ),
            (
                "macro_rules! parse { ($t:ident) => {} } mod a { impl X { parse!(Name); } }",
                2,
            ),
            (
                "macro_rules! parse { ($t:ident) => {} } fn inner() { parse!(Name); }",
                0,
            ),
            ("lib::parse!(Name);", 0),
            ("macro_rules! all { () => { impl Parse for Name {} } }", 1),
            ("macro_rules! name { ($a:expr) => { Name { a: $a } } }", 1),
            ("macro_rules! name { ($a:expr) => { stringify!(Name) } }", 0),
        ] {
            let project = project(&format!(
                "struct Name {{ a: u8 }} {code} fn f(name: Name) {{}}"
            ));
            let helpers = helpers(&project, &seen(project.named("f")), 0, false);
            let [helper] = &helpers[..] else {
                panic!("{code} {helpers:?}");
            };
            assert_eq!(helper.whole_code(&project).len(), 1 + count, "{code}");
        }
        // Also if it has another name here.
        let project = project(
            "struct Name { a: u8 } type Id = Name; fn make() -> X { Name { a: 1 } } fn f(id: Id) {}",
        );
        let helpers = helpers(&project, &seen(project.named("f")), 0, false);
        let count = |name: &str| {
            let helper = helpers.iter().find(|helper| helper.name == name);
            helper.map(|helper| helper.whole_code(&project).len())
        };
        assert_eq!(count("Id"), Some(1));
    }

    #[test]
    fn settings_of_a_macro() {
        let code = "fn f(name: X) { tracing::warn!(target: \"app\", other, name = is_ok); }";
        assert_eq!(names(code), ["0+ other", "0+ is_ok"]);
        let code = "make!(is_ok); fn f(id: X) { guard!(is_ok: id); }";
        assert_eq!(names(code), ["0+ guard!", "0+ is_ok"]);
    }

    #[test]
    fn names_that_a_macro_fills_in() {
        let code = "macro_rules! ensure { ($check:ident) => { $check(x); $crate::log() } } fn is_safe(x: u8) {}
            fn f(x: u8) { ensure!(is_safe); }";
        assert_eq!(names(code), ["1 ensure!", "1 is_safe"]);
        let code =
            "macro_rules! parse { ($t:ty) => {} } struct Name { a: u8 } fn f() { parse!(Name); }";
        assert_eq!(names(code), ["1 parse!", "1 :Name"]);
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
        let mut helper = Helper::of("A", true, Vec::new(), None);
        helper.add(Helper::of("A", false, Vec::new(), None));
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
}
