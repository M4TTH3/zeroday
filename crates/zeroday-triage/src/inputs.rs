//! Finds what a function in a variable can be, as in `fn f(is_safe: impl Fn(&str) -> bool)`.

use std::collections::HashSet;

use zeroday_ast::{File, Kind, MAX_TARGETS, NodeId, Place, Project, Tree};

use crate::verdict::Missing;

/// A parameter of a function, by its number. `self` counts too.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Input {
    function: Place,
    number: usize,
}

/// Where a value comes from.
#[derive(Default)]
struct Origin {
    /// The parameters of the function around it that are in it.
    inputs: Vec<Input>,
    /// Whether something else is in it that this function does not say, such as a field.
    is_unclear: bool,
}

impl Origin {
    fn of(project: &Project, value: Place) -> Self {
        let File { tree, names, .. } = project.file(value.file);
        let mut origin = Origin::default();
        let mut seen = HashSet::new();
        let mut open = vec![value.node];
        while let Some(node) = open.pop() {
            match tree.kind(node) {
                // Its code says what it is.
                Kind::Closure { .. } => {}
                Kind::Field { .. } => origin.is_unclear = true,
                Kind::Path { .. } => {
                    let Some(variable) = names.variable(node) else {
                        continue;
                    };
                    if !seen.insert(variable) {
                        continue;
                    }
                    origin.is_unclear |= names.otherwise(variable).is_some();
                    match created_by(project, tree, names.created_at(variable)) {
                        CreatedBy::Value(value) => open.push(value),
                        CreatedBy::Param(node, number) => origin.inputs.push(Input {
                            function: Place { node, ..value },
                            number,
                        }),
                        CreatedBy::Other => origin.is_unclear = true,
                    }
                }
                kind => kind.each_child(&mut |id| open.push(id)),
            }
        }
        origin
    }

    /// Whether all of it is in the code of the function around it.
    fn is_clear(&self) -> bool {
        self.inputs.is_empty() && !self.is_unclear
    }
}

/// What creates a variable.
enum CreatedBy {
    /// Something that takes it out of this value, such as `let` or `match`.
    Value(NodeId),
    /// This function, with the number of the parameter.
    Param(NodeId, usize),
    /// Something with a value that we do not know, or one that can change.
    Other,
}

fn created_by(project: &Project, tree: &Tree, variable: NodeId) -> CreatedBy {
    let is_changed = matches!(tree.kind(variable), Kind::Binding { mutable: true, .. });
    let mut around = tree.around(variable);
    let start = around.find(|&id| {
        !matches!(
            tree.kind(id),
            Kind::Pattern { .. } | Kind::Binding { .. } | Kind::Named { .. } | Kind::List { .. }
        )
    });
    let Some(start) = start else {
        return CreatedBy::Other;
    };
    let outer = tree.node(start).parent;
    match (tree.kind(start), outer.map(|id| (id, tree.kind(id)))) {
        (Kind::Param { .. }, Some((id, Kind::Function { params, .. }))) => {
            let number = params.iter().position(|&param| param == start);
            number.map_or(CreatedBy::Other, |number| CreatedBy::Param(id, number))
        }
        _ if is_changed => CreatedBy::Other,
        // `value.map(|variable| ..)`, if `map` is from a library.
        (Kind::Param { .. }, Some((id, Kind::Closure { .. }))) => {
            let call = tree.node(id).parent.map(|call| (call, tree.kind(call)));
            let Some((call, Kind::MethodCall { method, .. })) = call else {
                return CreatedBy::Other;
            };
            match project.calls().with_last_name(tree.text(*method)) {
                [] => CreatedBy::Value(call),
                _ => CreatedBy::Other,
            }
        }
        (
            Kind::Let {
                value: Some(value), ..
            }
            | Kind::LetCondition { value, .. }
            | Kind::For { over: value, .. },
            _,
        )
        | (Kind::Arm { .. }, Some((_, Kind::Match { on: value, .. }))) => CreatedBy::Value(*value),
        _ => CreatedBy::Other,
    }
}

/// The functions that say what is in a variable of another function.
pub struct Deciders {
    /// All functions that pass something in, up to those that decide.
    pub code: Vec<Place>,
    /// Those of them that only pass on what they got.
    open: HashSet<Place>,
    /// Those that give something that nobody can see.
    unclear: HashSet<Place>,
    /// Why this is not all.
    pub missing: Option<Missing>,
}

impl Deciders {
    /// Gives `None` if no other function of the project says anything about it.
    pub fn of(project: &Project, value: Place) -> Option<Self> {
        let origin = Origin::of(project, value);
        if origin.is_clear() {
            return None;
        }
        let mut deciders = Deciders {
            code: Vec::new(),
            open: HashSet::new(),
            unclear: HashSet::new(),
            missing: origin.is_unclear.then_some(Missing::NoCode),
        };
        let mut seen: HashSet<Input> = origin.inputs.iter().copied().collect();
        let mut open = origin.inputs;
        while let Some(input) = open.pop() {
            for call in input.calls(project) {
                let Some(call) = call else {
                    deciders.missing = Some(Missing::NoCode);
                    continue;
                };
                let tree = &project.file(call.file).tree;
                let caller = Place {
                    node: tree.item_around(call.node),
                    ..call
                };
                // Without one, it is passed on, as in `routes.add(read)`, and others call it.
                let origin = input
                    .given(tree, call)
                    .map(|value| Origin::of(project, value));
                if origin.as_ref().is_none_or(|origin| origin.is_unclear) {
                    deciders.missing = Some(Missing::NoCode);
                    deciders.unclear.insert(caller);
                }
                let inputs = origin.map(|origin| origin.inputs).unwrap_or_default();
                if !inputs.is_empty() {
                    deciders.open.insert(caller);
                }
                open.extend(inputs.into_iter().filter(|&input| seen.insert(input)));
                if !deciders.code.contains(&caller) {
                    deciders.code.push(caller);
                }
                if deciders.code.len() > MAX_TARGETS || seen.len() > MAX_TARGETS {
                    deciders.missing = Some(Missing::TooMuch);
                    return Some(deciders);
                }
            }
        }
        let functions = seen.iter().map(|input| input.function).collect::<Vec<_>>();
        let mut code = deciders.code.iter();
        let is_open = code.all(|at| deciders.open.contains(at) || functions.contains(at));
        if is_open && deciders.missing.is_none() {
            // It comes from others, who use this as a library. So it is not in the project.
            let is_public = |at: &Place| project.file(at.file).tree.marks(at.node).public;
            if functions.iter().any(is_public) {
                return None;
            }
            deciders.missing = Some(Missing::NoCode);
        }
        Some(deciders)
    }

    /// Whether the model already sees the function that decides. `callers` are those on the
    /// way here. If `is_route`, the route goes through them, so one of them calls this.
    pub fn is_known(&self, is_caller: impl Fn(Place) -> bool, is_route: bool) -> bool {
        let is_there = |of: &HashSet<Place>| of.iter().any(|&place| is_caller(place));
        let mut code = self.code.iter();
        !is_there(&self.unclear)
            && (is_route || !is_there(&self.open))
            && code.any(|&place| !self.open.contains(&place) && is_caller(place))
    }
}

impl Input {
    /// Every call that can go to the function. One is `None` if there can be more that nobody
    /// can see.
    fn calls(self, project: &Project) -> impl Iterator<Item = Option<Place>> {
        let File { tree, .. } = project.file(self.function.file);
        let name = project.name_of(self.function).unwrap_or_default();
        // Tests can give it what they want.
        let is_test = tree.is_test(self.function.node);
        let counts = move |at: &&Place| is_test || !project.file(at.file).tree.is_test(at.node);
        let is_method = tree.is_method(self.function.node);
        let mut outside = project
            .hidden()
            .outside_functions(name)
            .iter()
            .filter(counts);
        // If the name is too common, those that we would have to guess are left out.
        let is_cut = project.calls().with_last_name(name).len() > MAX_TARGETS
            || outside.any(|&at| is_used(project, at, name, is_method));
        // Those in a constant are outside too.
        let is_in_function = |call: &&Place| {
            let tree = &project.file(call.file).tree;
            let mut around = tree.around(call.node);
            around.any(|node| matches!(tree.kind(node), Kind::Function { .. }))
        };
        let callers = project.calls().callers(self.function).iter();
        let callers = callers.map(|caller| &caller.call);
        let callers = callers.filter(counts).filter(is_in_function);
        is_cut
            .then_some(None)
            .into_iter()
            .chain(callers.copied().map(Some))
    }

    /// What a call gives for this parameter.
    fn given(self, tree: &Tree, call: Place) -> Option<Place> {
        let node = match tree.kind(call.node) {
            Kind::Call { args, .. } => args.get(self.number),
            Kind::MethodCall { args, .. } => args.get(self.number.checked_sub(1)?),
            _ => None,
        };
        Some(Place {
            node: *node?,
            ..call
        })
    }
}

/// Whether some code outside of functions has the name of a function or method.
fn is_used(project: &Project, code: Place, name: &str, is_method: bool) -> bool {
    let tree = &project.file(code.file).tree;
    let tokens = tree.tokens(tree.node(code.node).span);
    let mut words = tokens
        .windows(2)
        .map(|two| (tree.text(two[0]), tree.text(two[1])));
    words.any(|(before, word)| {
        word == name
            && match before {
                "." => is_method,
                "::" => true,
                "fn" => false,
                _ => !is_method,
            }
    })
}

/// Whether a variable is a parameter with a type such as `impl Fn(&str) -> bool`.
pub fn holds_function(project: &Project, variable: Place) -> bool {
    let File { tree, names, .. } = project.file(variable.file);
    let Some(last) = names.variable(variable.node) else {
        return false;
    };
    let mut versions = names.each_version(last);
    versions.any(|one| is_function_input(project, tree, names.created_at(one)))
}

/// Whether this creates such a parameter.
fn is_function_input(project: &Project, tree: &Tree, created: NodeId) -> bool {
    let mut around = tree.around(created);
    let ty = around.find_map(|id| match tree.kind(id) {
        Kind::Param { ty, .. } => Some(*ty),
        _ => None,
    });
    let Some(ty) = ty.flatten() else {
        return false;
    };
    let is_function = |word: &str| project.hidden().is_function_type(word);
    let words = tree
        .tokens(tree.node(ty).span)
        .iter()
        .map(|&token| tree.text(token));
    words.clone().any(is_function)
        || around.any(|id| {
            // For `check: F` it is written where `F` is created.
            let mut generics = tree.generics(id).iter().map(|&name| tree.text(name));
            let name = generics.find(|name| words.clone().any(|word| word == *name));
            name.is_some_and(|name| {
                let signature = format!(" {}", tree.signature(tree.node(id).span));
                let bounds = signature.split_once(&format!(" {name} : "));
                bounds.is_some_and(|(_, bounds)| first_bound(bounds).any(is_function))
            })
        })
}

/// The words up to the end of the bounds of a type parameter, which is a `,` or `>` that is not
/// inside of other brackets.
fn first_bound(text: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0;
    text.split(' ').take_while(move |word| {
        match *word {
            "<" | "(" | "[" => depth += 1,
            ">" | ")" | "]" => depth -= 1,
            "," | "{" if depth == 0 => return false,
            _ => {}
        }
        depth >= 0
    })
}
