use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_sdk::{Code, Findings, Kind, Plugin, ProjectCx};

/// Reports an `unsafe impl<T> Send for Wrapper<T>`, or `Sync`, if nothing asks that `T` can be
/// used by several threads too. Safe code can then put an `Rc` or a `Cell` into the wrapper
/// and use it from two threads at once, which can break any memory.
///
/// To fix it, write what `T` needs, as in `unsafe impl<T: Send> Send for Wrapper<T>`. A type
/// that gives a `&T` to several threads needs `T: Sync` for its `Sync`, and one that lets
/// them take or change the `T` needs `T: Send` for that.
///
/// It only reports a type that other crates can use, and where safe code can put a `T` in or
/// get one out, through a public field or a function. So it leaves out one that only has a
/// `PhantomData<T>`, gives nothing but raw pointers, can only be made with an `unsafe fn`, or
/// keeps a `ThreadId` to check who uses it.
///
/// It misses
/// - a private type with such an `impl` inside of a public one,
/// - a `T: Send` that has to be `T: Sync` or the other way around. It only finds a `Sync` with
///   a function that gives out a `&T`, and not one that gives a guard,
/// - a `T` with a trait from a library that we do not know, since that can ask for `Send`,
/// - a field with a `T::Item`, and an `impl` in a `macro_rules`.
pub struct SendWithoutBound;

/// What a `#[derive(..)]` can have so that anybody can make a value. The last two are from
/// libraries.
const DEFAULTS: &[&str] = &["Default", "DefaultNoBound", "SmartDefault"];

/// The traits of std that say nothing about threads, without operators such as `Add`.
const SAYS_NOTHING: &[&str] = &[
    "Allocator",
    "Any",
    "AsMut",
    "AsRef",
    "Borrow",
    "BorrowMut",
    "BufRead",
    "BuildHasher",
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Deref",
    "DerefMut",
    "Display",
    "DoubleEndedIterator",
    "Drop",
    "Eq",
    "Error",
    "ExactSizeIterator",
    "Extend",
    "Fn",
    "FnMut",
    "FnOnce",
    "From",
    "FromIterator",
    "FromStr",
    "FusedIterator",
    "Future",
    "Hash",
    "Hasher",
    "Into",
    "IntoFuture",
    "IntoIterator",
    "Iterator",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Read",
    "RefUnwindSafe",
    "Seek",
    "Sized",
    "ToOwned",
    "ToString",
    "TryFrom",
    "TryInto",
    "Unpin",
    "UnwindSafe",
    "Write",
];

/// How many types in each other it looks through.
const MAX_DEPTH: usize = 10;

impl Plugin for SendWithoutBound {
    fn id(&self) -> &'static str {
        "send-without-bound"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let promises = cx.find(|code| {
            let is_it = thread_trait(code).is_some() && code.is_unsafe() && !code.is_test();
            is_it && !type_parameters(code).is_empty()
        });
        if promises.is_empty() {
            return;
        }
        let project = Types::new(cx);
        for promise in promises {
            if let Some(message) = project.problem(promise) {
                out.report(promise, message);
            }
        }
    }
}

/// `Send` or `Sync`, for an `impl` of one of them.
fn thread_trait<'a>(code: Code<'a>) -> Option<&'a str> {
    let interface = interface(code)?.name();
    matches!(interface, "Send" | "Sync").then_some(interface)
}

/// The types of a project, and what can be done with them.
#[derive(Default)]
struct Types<'a> {
    types: HashMap<String, Code<'a>>,
    traits: HashMap<String, Code<'a>>,
    /// Every `impl` of a type.
    impls: HashMap<String, Vec<Code<'a>>>,
    functions: Vec<Code<'a>>,
    /// The files of modules that others cannot see, such as `src/a` for `src/a.rs` and
    /// `src/a/mod.rs`.
    private: HashSet<String>,
    /// What a `pub use` brings in, and whether that is everything in there.
    exported: HashSet<(String, bool)>,
    /// The types that have a value of their first, second or other type in them. So this has
    /// `(Node, 0)` for a `struct Node<T> { value: Box<T> }`.
    holders: HashSet<(Code<'a>, usize)>,
    /// What [`start_of`] gave. An `impl` can have thousands of functions, and each asks again
    /// what is written before them.
    starts: RefCell<HashMap<Code<'a>, Rc<[Code<'a>]>>>,
    /// What [`Types::reaches`] gave.
    reached: RefCell<HashMap<Promise<'a>, Option<Code<'a>>>>,
}

/// Some code that has a `T`, such as an `impl<T> Wrapper<T>`, and what it calls it.
#[derive(Clone, Copy)]
struct Generic<'a> {
    name: &'a str,
    /// The `impl` around it, which says what `Self` and `Self::Item` are.
    block: Option<Code<'a>>,
}

/// What somebody promised about a type.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Promise<'a> {
    of: Code<'a>,
    /// Which of its types is the `T`.
    number: usize,
    /// `Send` or `Sync`.
    is: &'a str,
    /// The `T` has to be `Send`, but not `Sync`.
    has_send: bool,
}

impl<'a> Types<'a> {
    fn new(cx: &ProjectCx<'a>) -> Self {
        let mut all = Types::default();
        let mut generic = Vec::new();
        for code in cx.find(|code| !code.is_test()) {
            let named = || code.full_names().into_iter().map(|name| (name, code));
            match code.kind() {
                Kind::TypeDef { .. } | Kind::TypeAlias { .. } => {
                    all.types.extend(named());
                    let names = type_parameters(code).into_iter().enumerate();
                    generic.extend(names.map(|(number, name)| (code, number, name)));
                }
                Kind::Interface { .. } => all.traits.extend(named()),
                Kind::Function { .. } => all.functions.push(code),
                Kind::Module { .. } if !code.is_public() => {
                    let home = module_path(code.file());
                    all.private.insert(format!("{home}/{}", code.name()));
                }
                Kind::Impl { target, .. } => {
                    for name in code.at(*target).full_names() {
                        all.impls.entry(name).or_default().push(code);
                    }
                }
                Kind::Import { star, .. } if code.is_public() => {
                    all.exported.extend(named().map(|(name, _)| (name, *star)));
                }
                _ => {}
            }
        }
        // A type can have the value in another type, so each round finds more.
        for _ in 0..MAX_DEPTH {
            let is_holder = |&&(ty, _, name): &&(Code<'a>, usize, &'a str)| {
                let own = Generic { name, block: None };
                fields(ty).any(|field| all.has(field, own))
            };
            let holders = generic.iter().filter(is_holder);
            let holders: HashSet<_> = holders.map(|&(ty, number, _)| (ty, number)).collect();
            if holders.len() == all.holders.len() {
                break;
            }
            all.holders = holders;
        }
        all
    }

    /// What to say about an `unsafe impl` of `Send` or `Sync`, if a `T` in it needs a bound.
    fn problem(&self, code: Code<'a>) -> Option<String> {
        let target = target(code)?;
        let of = self.definition(target)?;
        if !self.is_seen(of) || of.inside().any(is_about_threads) {
            return None;
        }
        let is = thread_trait(code)?;
        let mut names = type_parameters(code).into_iter();
        let (name, has_send, by) = names.find_map(|name| {
            let number = arguments(target).iter().position(|&ty| is_only(ty, name))?;
            let has_send = self.asks(code, name, "Send");
            if self.asks(code, name, "Sync") || has_send && is == "Send" {
                return None;
            }
            let promise = Promise {
                of,
                number,
                is,
                has_send,
            };
            // A file can say the same thousands of times.
            let earlier = self.reached.borrow().get(&promise).copied();
            let by = earlier.unwrap_or_else(|| self.reaches(promise));
            self.reached.borrow_mut().insert(promise, by);
            Some((name, has_send, by?))
        })?;
        let by = match by.kind() {
            Kind::Function { .. } => format!("`{}`", by.name()),
            _ if by.name().is_empty() => "its public field".to_owned(),
            _ => format!("the public field `{}`", by.name()),
        };
        let (example, harm) = match is {
            "Send" => ("Rc", "take one to another thread"),
            _ => ("Cell", "use one from several threads at once"),
        };
        let (every, fix) = match has_send {
            true => (" that is `Send`", format!("`{name}: Sync`")),
            false => (
                "",
                format!("what `{name}` needs, such as `{name}: Send` or `{name}: Sync`"),
            ),
        };
        Some(format!(
            "this makes `{}` `{is}` for every `{name}`{every}, also for one such as `{example}` \
             that only one thread may use. With {by}, safe code can then {harm}, which can break \
             any memory. Write {fix}",
            of.name()
        ))
    }

    /// The same as [`start_of`], but only looks once.
    fn start_of(&self, code: Code<'a>) -> Rc<[Code<'a>]> {
        let mut starts = self.starts.borrow_mut();
        let start = starts.entry(code).or_insert_with(|| start_of(code).into());
        start.clone()
    }

    /// The type in the project that some code names.
    fn definition(&self, ty: Code<'a>) -> Option<Code<'a>> {
        let mut names = ty.full_names().into_iter();
        names.find_map(|name| self.types.get(&name)).copied()
    }

    /// Whether other crates can use a type or trait.
    fn is_seen(&self, ty: Code<'a>) -> bool {
        if !ty.is_public() || ty.function().is_some() {
            return false;
        }
        let is_hidden =
            |code: Code| matches!(code.kind(), Kind::Module { .. }) && !code.is_public();
        let file = module_path(ty.file());
        let mut folders = file.match_indices('/').map(|(end, _)| &file[..end]);
        if !self.private.contains(file)
            && !folders.any(|folder| self.private.contains(folder))
            && !ty.around().any(is_hidden)
        {
            return true;
        }
        ty.full_names().into_iter().any(|name| {
            let mut around = name.match_indices("::").map(|(end, _)| &name[..end]);
            // The first one is the package itself.
            around.next();
            let exports = |name: &str, star| self.exported.contains(&(name.to_owned(), star));
            exports(&name, false)
                || around.any(|module| exports(module, true) || exports(module, false))
        })
    }

    /// Whether some code only takes a `T` that is `wanted`, which is `Send` or `Sync`. This is
    /// also so if it has a trait that we do not know.
    fn asks(&self, code: Code<'a>, name: &str, wanted: &str) -> bool {
        let start = self.start_of(code);
        let lists = start.iter().copied();
        let lists = lists.filter(|part| matches!(other(*part), "type_parameters" | "where_clause"));
        let mut bounds = lists.flat_map(children).filter(|bound| {
            let first = children(*bound).into_iter().next();
            first.is_some_and(|first| first.inside().any(|ty| is_only(ty, name)))
        });
        bounds.any(|bound| self.has_bound(bound, wanted))
    }

    /// Whether something like `T: Job` asks for `Send`, or the `trait Job` does.
    fn has_bound(&self, bound: Code<'a>, wanted: &str) -> bool {
        let mut seen = HashSet::new();
        let mut open = vec![bound];
        while let Some(code) = open.pop() {
            let lists = start_of(code).into_iter().chain(children(code));
            let bounds = lists.filter(|list| other(*list) == "trait_bounds");
            for mut bound in bounds.flat_map(children) {
                if other(bound) == "higher_ranked_trait_bound" {
                    bound = children(bound).pop().unwrap_or(bound);
                }
                let name = bound.name();
                if !matches!(bound.kind(), Kind::NamedType { .. })
                    || matches!(name, "Send" | "Sync") && name != wanted
                {
                    continue;
                }
                let mut names = bound.full_names().into_iter();
                match names.find_map(|name| self.traits.get(&name)).copied() {
                    _ if name == wanted => return true,
                    // Only this project can give such a trait to a type.
                    Some(own) if !self.is_seen(own) => return true,
                    Some(own) if seen.insert(own) => {
                        open.push(own);
                        let clauses = start_of(own).into_iter();
                        let clauses = clauses.filter(|code| other(*code) == "where_clause");
                        let about_self = |code: &Code| code.text().starts_with("Self");
                        open.extend(clauses.flat_map(children).filter(about_self));
                    }
                    Some(_) => {}
                    None if !SAYS_NOTHING.contains(&name) => return true,
                    None => {}
                }
            }
        }
        false
    }

    /// What lets safe code put a `T` into a type or get one out. For `Sync`, that has to work
    /// with only a `&` to it.
    fn reaches(&self, promise: Promise<'a>) -> Option<Code<'a>> {
        let Promise { of, number, .. } = promise;
        let makers = self.makers(of, number);
        let open = makers.iter().filter(|one| self.is_open(**one, promise));
        let mut open = open.peekable();
        let is_default = DEFAULTS.iter().any(|name| of.derives(name));
        if !makers.is_empty() && open.peek().is_none() && !is_default {
            return None;
        }
        // Without a `T` in it, one can still be behind a pointer to something else, or a number.
        let has_value = self.holders.contains(&(of, number));
        let maker = open.find(|(function, own)| self.takes(*function, *own, !has_value));
        if !has_value && maker.is_none() {
            return None;
        }
        let own = Generic {
            name: type_parameters(of).get(number)?,
            block: None,
        };
        let is_usable =
            |field: &Code<'a>| is_public_field(of, *field) && self.has_value(*field, own);
        if let Some(field) = fields(of).find(is_usable).filter(|_| !promise.has_send) {
            return Some(field);
        }
        let mut names = of.full_names().into_iter();
        let blocks = names.find_map(|name| self.impls.get(&name));
        let functions = blocks
            .into_iter()
            .flatten()
            .flat_map(|block| children(*block));
        let functions = functions.filter_map(|function| {
            let own = self.name_in(function, target(function.parent()?)?, number)?;
            Some((function, own))
        });
        let mut functions = functions.filter(|&one| self.is_open(one, promise));
        let is_shared = promise.is == "Sync";
        let function = functions.find(|&(function, own)| {
            if is_shared && !has_shared_self(function) {
                false
            } else if promise.has_send {
                self.lends(function, own)
            } else {
                self.gives(function, own, of) || self.takes(function, own, is_shared)
            }
        });
        let function = function.or(maker.copied().filter(|_| !is_shared));
        function.map(|(function, _)| function)
    }

    /// The functions that others can call to get such a type.
    fn makers(&self, of: Code<'a>, number: usize) -> Vec<(Code<'a>, Generic<'a>)> {
        let makers = self.functions.iter().filter_map(|&function| {
            let is_method = || {
                let own = function.self_type();
                own.and_then(|ty| self.definition(ty)) == Some(of)
            };
            let mut parts = result(function)?.inside();
            let made = parts.find(|ty| {
                is_only(*ty, "Self") && is_method()
                    || ty.name() == of.name() && self.definition(*ty) == Some(of)
            })?;
            // One like `clone(&self)` needs one that is there already.
            if self_param(function).is_some() && is_method() {
                return None;
            }
            let made = match is_only(made, "Self") {
                true => function.self_type()?,
                false => made,
            };
            Some((function, self.name_in(function, made, number)?))
        });
        makers.collect()
    }

    /// What a function that others can call says for the `T` of a type such as `Wrapper<T>`.
    /// `None` if it is something else, such as a `u8`.
    fn name_in(&self, function: Code<'a>, ty: Code<'a>, number: usize) -> Option<Generic<'a>> {
        let name = arguments(ty).get(number)?.name();
        let block = function.parent().filter(|block| target(*block).is_some());
        let is_seen = function.is_public() || block.and_then(interface).is_some();
        let mut places = block.into_iter().chain([function]);
        let is_generic = places.any(|code| names_in(&self.start_of(code)).contains(&name));
        (is_seen && is_generic).then_some(Generic { name, block })
    }

    /// Whether safe code can call a function with a `T` that the promise forgets.
    fn is_open(&self, (function, own): (Code<'a>, Generic<'a>), promise: Promise<'a>) -> bool {
        let mut places = own.block.into_iter().chain([function]);
        let asks = |code| {
            self.asks(code, own.name, "Sync")
                || !promise.has_send && self.asks(code, own.name, "Send")
        };
        !function.is_unsafe() && !places.any(asks)
    }

    /// Whether a function gives out a `T`, as its result or to a function that it calls.
    fn gives(&self, function: Code<'a>, own: Generic<'a>, of: Code<'a>) -> bool {
        let is_it = |ty: Code<'a>| self.definition(ty) == Some(of) || is_only(ty, "Self");
        let result = result(function);
        if result.is_some_and(|ty| !ty.inside().any(is_it) && self.has_value(ty, own)) {
            return true;
        }
        let Kind::Function { body, .. } = function.kind() else {
            return false;
        };
        let parts = start_of(function).into_iter().chain(children(function));
        let parts = parts.filter(|part| body.is_none_or(|body| function.at(body) != *part));
        let mut closures = parts.flat_map(Code::inside);
        closures.any(|code| {
            let inputs = children(code).into_iter();
            let mut inputs = inputs.filter(|input| other(*input) == "parameters");
            other(code) == "function_type" && inputs.any(|input| self.has_value(input, own))
        })
    }

    /// Whether the result is a `&T`, also in an `Option`. A guard around it can make sure that
    /// only one thread has it.
    fn lends(&self, function: Code<'a>, own: Generic<'a>) -> bool {
        let Some(ty) = result(function) else {
            return false;
        };
        let is_plain =
            |ty: Code| arguments(ty).is_empty() || matches!(ty.name(), "Option" | "Result");
        // The tree has no `&`, so only the text says so.
        let start = function.text().split('{').next().unwrap_or_default();
        let mut ends = start.rsplit("->");
        let written = ends.find(|end| end.contains(ty.text()));
        written.is_some_and(|written| written.contains('&'))
            && ty.inside().all(is_plain)
            && self.has_value(ty, own)
    }

    /// Whether a function gets a `T`. If `by_value`, a `&T` does not count.
    fn takes(&self, function: Code<'a>, own: Generic<'a>, by_value: bool) -> bool {
        let Kind::Function { params, .. } = function.kind() else {
            return false;
        };
        params.iter().any(|&param| match function.at(param).kind() {
            Kind::Param { ty: Some(ty), .. } => {
                let ty = function.at(*ty);
                let written = function.at(param).text();
                let before = written.strip_suffix(ty.text()).unwrap_or(written);
                self.has_value(ty, own) && !(by_value && before.contains('&'))
            }
            _ => false,
        })
    }

    /// Whether there is a `T` in a type, and not only a pointer to one.
    fn has_value(&self, ty: Code<'a>, own: Generic<'a>) -> bool {
        let is_pointer = |code: Code| {
            other(code) == "pointer_type" || matches!(code.name(), "AtomicPtr" | "NonNull")
        };
        self.has(ty, own) && !ty.inside().any(is_pointer)
    }

    /// Whether there is a `T` in a type or field.
    fn has(&self, ty: Code<'a>, own: Generic<'a>) -> bool {
        let mut block = own.block;
        let mut open = vec![ty];
        while let Some(ty) = open.pop() {
            if is_only(ty, own.name) {
                return true;
            }
            match ty.kind() {
                Kind::NamedType { .. } if ty.name() == "PhantomData" => {}
                Kind::Other {
                    name: "function_type" | "dyn",
                    ..
                } => {}
                Kind::NamedType { segments, .. } => {
                    let is_own = segments.len() == 2 && ty.text_of(segments[0]) == "Self";
                    let of_block = block.filter(|_| is_own);
                    if let Some(alias) = of_block.and_then(|block| associated(block, ty.name())) {
                        // Only once, since strange code can say that it is itself.
                        block = None;
                        open.push(alias);
                    } else if let Some(of) = self.definition(ty) {
                        let given = arguments(ty).into_iter().enumerate();
                        let held = given.filter(|(at, _)| self.holders.contains(&(of, *at)));
                        open.extend(held.map(|(_, given)| given));
                    } else if !ty.is_from("crate") {
                        // One of this project can come from a macro, and we do not know it.
                        open.extend(arguments(ty));
                    }
                }
                _ => open.extend(children(ty)),
            }
        }
        false
    }
}

/// Whether a type has an id or a list for each thread, and so makes sure who uses it.
fn is_about_threads(code: Code) -> bool {
    let name = code.name().replace('_', "").to_lowercase();
    name.contains("threadid") || name.contains("threadlocal")
}

/// Where the modules in a file are. The `mod b` in `src/a.rs` is `src/a/b`.
fn module_path(file: &str) -> &str {
    let path = file.strip_suffix(".rs").unwrap_or(file);
    match path.rsplit_once('/') {
        Some((folder, "lib" | "main" | "mod")) => folder,
        _ => path,
    }
}

/// The name of code that has no kind of its own.
fn other(code: Code) -> &'static str {
    match code.kind() {
        Kind::Other { name, .. } => name,
        _ => "",
    }
}

fn children(code: Code) -> Vec<Code> {
    let mut all = Vec::new();
    code.kind()
        .each_child(&mut |child| all.push(code.at(child)));
    all
}

/// What is written before the `{` of a definition, such as `<T>` and `where T: Send`.
fn start_of(code: Code) -> Vec<Code> {
    let first = children(code).into_iter().next();
    let start = code.inside().take_while(|part| Some(*part) != first);
    start.filter(|part| part.parent() == Some(code)).collect()
}

/// The names in the `<T, const N: usize>` of a definition without lifetimes.
fn type_parameters<'a>(code: Code<'a>) -> Vec<&'a str> {
    names_in(&start_of(code))
}

/// The same for what [`start_of`] gave.
fn names_in<'a>(start: &[Code<'a>]) -> Vec<&'a str> {
    let all = start
        .iter()
        .copied()
        .filter(|part| other(*part) == "type_parameters")
        .flat_map(children);
    let named = all.filter(|one| other(*one) != "lifetime_parameter");
    named
        .filter_map(|one| Some(children(one).first()?.name()))
        .collect()
}

/// The types in the `<..>` of a type, without lifetimes and numbers.
fn arguments(ty: Code) -> Vec<Code> {
    match ty.kind() {
        Kind::NamedType { types, .. } => types.iter().map(|&part| ty.at(part)).collect(),
        _ => Vec::new(),
    }
}

/// Whether a type is only this name.
fn is_only(ty: Code, name: &str) -> bool {
    match ty.kind() {
        Kind::NamedType { segments, .. } => segments.len() == 1 && ty.name() == name,
        _ => false,
    }
}

/// The fields of a type, also those of each case of an enum. For a `type A<T> = B<T>`, it is
/// the `B<T>`.
fn fields(of: Code) -> impl Iterator<Item = Code> {
    of.inside().filter(move |code| match of.kind() {
        Kind::TypeAlias { ty, .. } => *code == of.at(*ty),
        _ => matches!(code.kind(), Kind::FieldDef { .. }),
    })
}

/// Whether others can use a field. In a `struct Id(pub u64)`, only the text says so.
fn is_public_field(of: Code, field: Code) -> bool {
    let written = format!("pub {}", field.text());
    let mut ends = of
        .text()
        .match_indices(&written)
        .map(|(at, _)| &of.text()[at + written.len()..]);
    field.is_public() || ends.any(|end| end.trim_start().starts_with([',', ')']))
}

/// The type that an `impl` is for.
fn target(block: Code) -> Option<Code> {
    match block.kind() {
        Kind::Impl { target, .. } => Some(block.at(*target)),
        _ => None,
    }
}

/// The trait of an `impl`.
fn interface(block: Code) -> Option<Code> {
    match block.kind() {
        Kind::Impl { interface, .. } => interface.map(|interface| block.at(interface)),
        _ => None,
    }
}

fn result(function: Code) -> Option<Code> {
    match function.kind() {
        Kind::Function { result, .. } => result.map(|result| function.at(result)),
        _ => None,
    }
}

fn self_param(function: Code) -> Option<Code> {
    let Kind::Function { params, .. } = function.kind() else {
        return None;
    };
    let first = function.at(*params.first()?);
    match first.kind() {
        Kind::Param { pattern, .. } => (first.at(*pattern).name() == "self").then_some(first),
        _ => None,
    }
}

/// Whether it has a `&self`, which several threads can have at once.
fn has_shared_self(function: Code) -> bool {
    self_param(function)
        .is_some_and(|param| param.text().contains('&') && !param.text().contains("mut"))
}

/// What an `impl` says some type such as `Item` is.
fn associated<'a>(block: Code<'a>, name: &str) -> Option<Code<'a>> {
    children(block)
        .into_iter()
        .find_map(|item| match item.kind() {
            Kind::TypeAlias { ty, .. } if item.name() == name => Some(item.at(*ty)),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    /// A type with a `Send`, and what is in its `impl`.
    fn holder(ty: &str, functions: &str) -> String {
        format!(
            "{ty}
            unsafe impl<T> Send for Holder<T> {{}}
            impl<T> Holder<T> {{ {functions} }}"
        )
    }

    fn finds(code: &str, count: usize) {
        check(SendWithoutBound)
            .file("src/lib.rs", code)
            .finds(count);
    }

    /// Each of them can ask for something else, so all are looked at.
    #[test]
    fn a_type_can_have_very_many_functions() {
        let ty = format!(
            "pub struct Holder<T>(*mut T); {}",
            "unsafe impl<T> Send for Holder<T> {}".repeat(400)
        );
        let functions = "pub fn a(x: u8) -> Holder<u8> {}".repeat(400);
        finds(&holder(&ty, &functions), 0);
        let bug = "pub fn new(value: T) -> Self { todo!() }";
        let with_bug = holder(&ty, &(functions + bug));
        let time = check(SendWithoutBound)
            .file("src/lib.rs", &with_bug)
            .work_time(401);
        // It looked through all functions again for each function, which took minutes.
        assert!(time.as_secs() < 20, "{time:?}");
    }

    #[test]
    fn finds_a_type_that_gets_or_gives_a_value() {
        let boxed = "pub struct Holder<T> { value: Box<T> }";
        finds(
            &holder(boxed, "pub fn new(value: T) -> Self { todo!() }"),
            1,
        );
        finds(
            &holder(boxed, "pub fn take(self) -> Option<T> { todo!() }"),
            1,
        );
        let pointer = "struct Node<T> { value: T, next: *mut Node<T> }
            pub struct Holder<T> { first: *mut Node<T> }";
        finds(
            &holder(pointer, "pub fn pop(&mut self) -> Option<T> { todo!() }"),
            1,
        );
        let with = "pub fn with(&self, f: impl FnOnce(&T)) { todo!() }";
        finds(&holder(pointer, with), 1);
        let with = "pub fn with<F: FnOnce(&mut T)>(&self, f: F) { todo!() }";
        finds(&holder(pointer, with), 1);
        finds(&holder("pub struct Holder<T> { pub value: T }", ""), 1);
        finds(&holder("pub struct Holder<T>(pub T);", ""), 1);
        finds(
            &holder(
                "pub enum Holder<T> { One(T), None }",
                "pub fn get(self) -> T { todo!() }",
            ),
            1,
        );
    }

    #[test]
    fn finds_what_a_trait_gives() {
        let code = "pub struct Items<K, V> { first: NonNull<(K, V)> }
            unsafe impl<K: Send, V> Send for Items<K, V> {}
            impl<A, B> Iterator for Items<A, B> {
                type Item = (A, B);
                fn next(&mut self) -> Option<Self::Item> { todo!() }
            }";
        finds(code, 1);
        // The `V` is not in there.
        finds(&code.replace("(A, B);", "A;").replace("(K, V)", "K"), 0);
    }

    #[test]
    fn looks_through_other_types() {
        let code = |field: &str| {
            let ty = format!(
                "struct Mark<A> {{ of: PhantomData<A> }}
                struct Both<A, B> {{ a: Mark<A>, b: Vec<B>, next: Option<Box<Both<A, B>>> }}
                type Swapped<A, B> = Both<B, A>;
                pub struct Holder<T> {{ field: {field} }}"
            );
            holder(&ty, "pub fn new(value: &T) -> Self { todo!() }")
        };
        finds(&code("Both<u8, T>"), 1);
        finds(&code("Both<u8, Both<u8, (T, u8)>>"), 1);
        finds(&code("Swapped<T, u8>"), 1);
        finds(&code("Both<T, u8>"), 0);
        finds(&code("Both<u8, Mark<T>>"), 0);
        finds(&code("Swapped<u8, T>"), 0);
    }

    #[test]
    fn finds_a_value_behind_a_number() {
        let ty = "pub struct Holder<T> { at: AtomicUsize, of: PhantomData<*mut T> }";
        finds(&holder(ty, "pub fn new(value: T) -> Self { todo!() }"), 1);
        // Nothing puts a `T` in.
        finds(
            &holder(
                ty,
                "pub fn new() -> Self { todo!() } pub fn read(&self) -> T { todo!() }",
            ),
            0,
        );
    }

    #[test]
    fn needs_a_shared_way_for_sync() {
        let code = |function: &str| {
            format!(
                "pub struct Holder<T> {{ value: UnsafeCell<T> }}
                unsafe impl<T> core::marker::Sync for Holder<T> {{}}
                impl<T> Holder<T> {{
                    pub fn new(value: T) -> Self {{ todo!() }}
                    pub {function} {{ todo!() }}
                }}"
            )
        };
        finds(&code("fn get(&self) -> &T"), 1);
        finds(&code("fn set(&self, value: T)"), 1);
        // Only one thread can have a `&mut`.
        finds(&code("fn get(&mut self) -> &mut T"), 0);
        finds(&code("fn into_inner(self) -> T"), 0);
        finds(&code("fn is_it(&self, other: &T) -> bool"), 0);
        finds(&code("unsafe fn get(&self) -> &T"), 0);
        finds(&code("fn get(&self) -> *mut T"), 0);
    }

    #[test]
    fn finds_a_send_that_has_to_be_sync() {
        let code = |function: &str| {
            format!(
                "pub struct Holder<T> {{ value: UnsafeCell<T> }}
                unsafe impl<T: Send> Sync for Holder<T> {{}}
                impl<T: Send> Holder<T> {{
                    pub fn new(value: T) -> Self {{ todo!() }}
                    pub {function} {{ let f = |a: T| -> T {{ a }}; todo!() }}
                }}"
            )
        };
        finds(&code("fn get(&self) -> &T"), 1);
        finds(&code("fn get<'a>(&'a self) -> Option<&'a T>"), 1);
        finds(&code("fn get(&self) -> Result<&[T], ()>"), 1);
        // These can make sure that only one thread has it.
        finds(&code("fn lock(&self) -> Guard<'_, T>"), 0);
        finds(&code("fn inner(&self) -> &Mutex<T>"), 0);
        finds(&code("fn with(&self, f: impl FnOnce(&mut T))"), 0);
        finds(&code("fn take(&self) -> T"), 0);
        finds(&code("fn get(&self) -> &T where T: Sync"), 0);
        // Each thread has its own.
        let of_thread = code("fn get(&self) -> &T").replace("Holder", "ThreadLocal");
        finds(&of_thread, 0);
    }

    #[test]
    fn finds_what_a_function_makes() {
        let code = "pub struct Holder<T> { value: Rc<T> }
            unsafe impl<T> Send for Holder<T> {}
            pub fn hold<T>(value: T) -> Holder<T> { todo!() }";
        finds(code, 1);
        // Dropping it is no problem if only one thread can have it.
        finds(&code.replace("Send", "Sync"), 0);
        finds(&code.replace("hold<T>", "hold<T: Send>"), 0);
        finds(&code.replace("(value: T)", "()"), 0);
    }

    #[test]
    fn accepts_a_bound() {
        let code = |start: &str, end: &str| {
            format!(
                "pub trait Job: Task {{}} pub trait Task: Send {{}}
                pub trait Plain: Clone {{}}
                pub trait Shared where Self: Sync {{}}
                mod private {{ pub trait Sealed {{}} }}
                pub trait Kind: private::Sealed {{}}
                pub struct Holder<T> {{ pub value: T }}
                unsafe impl<{start}> Send for Holder<T> {end} {{}}"
            )
        };
        finds(&code("T: Send", ""), 0);
        finds(&code("T: ?Sized + Sync", ""), 0);
        finds(&code("T", "where T: std::marker::Send"), 0);
        finds(&code("T", "where Box<T>: Send"), 0);
        finds(&code("T", "where for<'a> &'a T: Send"), 0);
        finds(&code("T: Job", ""), 0);
        finds(&code("T: Shared", ""), 0);
        // Only the project says which types are such a kind.
        finds(&code("T: Kind", ""), 0);
        // We do not know what this one asks for.
        finds(&code("T: other::Job", ""), 0);
        finds(&code("T: ?Sized + Clone + 'static", ""), 1);
        finds(&code("T: Plain", ""), 1);
        finds(&code("T", "where T: Fn(u8) -> u8"), 1);
    }

    #[test]
    fn accepts_a_type_that_needs_a_bound_to_be_made() {
        let ty = "pub struct Holder<T> { value: *mut T }";
        let get = "pub fn get(self) -> T { todo!() }";
        let code = holder(ty, get);
        finds(&code, 1);
        finds(
            &format!("{code} pub fn start<T: Send>() -> io::Result<Holder<T>> {{ todo!() }}"),
            0,
        );
        finds(
            &format!("{code} impl<T: Send> Holder<T> {{ pub fn new() -> Self {{ todo!() }} }}"),
            0,
        );
        finds(
            &format!("{code} impl<T> Holder<T> {{ pub unsafe fn new() -> Self {{ todo!() }} }}"),
            0,
        );
        finds(
            &format!("{code} pub fn start<T>() -> Holder<T> {{ todo!() }}"),
            1,
        );
        let start = "impl<T: Send> Holder<T> { pub fn new() -> Self { todo!() } }";
        finds(&format!("#[derive(Default)] {code} {start}"), 1);
    }

    #[test]
    fn leaves_out_types_without_a_value() {
        let new = "pub fn new() -> Self { todo!() } pub fn run(&self) -> T { todo!() }";
        for field in [
            "PhantomData<T>",
            "fn() -> T",
            "Box<dyn Fn(T)>",
            "Marker<T>",
            "T::Id",
        ] {
            let ty = format!(
                "struct Marker<T> {{ id: u64, of: PhantomData<T> }}
                pub struct Holder<T> {{ field: {field} }}"
            );
            finds(&holder(&ty, new), 0);
        }
        // Only a raw pointer comes out.
        let ty = "pub struct Holder<T>(pub *const T);";
        finds(&holder(ty, "pub fn get(self) -> *const T { self.0 }"), 0);
        // It says so if another thread uses it.
        for owner in ["owner: ThreadId", "thread_id: NonZeroUsize"] {
            let ty = format!("pub struct Holder<T> {{ value: T, {owner} }}");
            finds(&holder(&ty, "pub fn new(value: T) -> Self { todo!() }"), 0);
        }
    }

    #[test]
    fn leaves_out_types_that_others_cannot_use() {
        let new = "pub fn new(value: T) -> Self { todo!() }";
        finds(&holder("struct Holder<T> { value: T }", new), 0);
        finds(&holder("pub(crate) struct Holder<T> { value: T }", new), 0);
        let code = holder("pub struct Holder<T> { value: T }", new);
        finds(&format!("fn f() {{ {code} }}"), 0);
        finds(&format!("mod a {{ {code} }}"), 0);
        finds(&format!("pub mod a {{ {code} }}"), 1);
        for (lib, count) in [
            ("mod a;", 0),
            ("pub mod a;", 1),
            ("mod a; pub use a::Holder;", 1),
            ("mod a; pub use a::*;", 1),
            ("mod a; pub(crate) use a::Holder;", 0),
        ] {
            check(SendWithoutBound)
                .file("src/lib.rs", lib)
                .file("src/a.rs", &code)
                .finds(count);
        }
    }

    #[test]
    fn leaves_out_types_without_a_parameter() {
        finds(
            "pub struct A { pub a: *mut u8 } unsafe impl Send for A {}",
            0,
        );
        finds(
            "pub struct A<T> { pub a: T } unsafe impl Send for A<u8> {}",
            0,
        );
        finds("pub struct A<T> { pub a: T } impl<T> !Send for A<T> {}", 0);
        let code = "pub struct A<'a, T, const N: usize> { pub a: &'a [T; N] }
            unsafe impl<'a, T: Sync, const N: usize> Send for A<'a, T, N> {}";
        finds(code, 0);
        finds(&code.replace("T: Sync", "T"), 1);
    }
}
