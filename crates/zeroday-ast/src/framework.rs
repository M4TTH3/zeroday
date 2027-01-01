//! How web frameworks find the functions of a project.
//!
//! A list can say what one call does. It cannot say that `route("/users", get(load))` gives the
//! requests for `/users` to `load`, so that is code: a [`Framework`] in a library file.

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::project::{Place, Project};

/// Everything that zeroday asks about web frameworks. All of them together answer with
/// [`Libraries`](crate::Libraries), which says no if there are none.
pub trait Framework: fmt::Debug + Send + Sync {
    /// What they fill in with something that a visitor sent. With `is_about_paths`, only what can
    /// lead out of a folder counts.
    fn visitors(&self, project: &Project, is_about_paths: bool) -> Visitors;

    /// Whether an attribute such as `#[get("/")]` says that a function answers requests.
    fn answers_requests(&self, project: &Project, function: Place) -> bool;

    /// Whether a call is something like `get(load)`, or a method of it.
    fn takes_a_handler(&self, project: &Project, call: Place) -> bool;

    /// Whether all that a function does with the input with this number is to give it to a server,
    /// as in `fn read<H>(run: H) -> MethodRouter { get(run) }`. Then only a visitor gets what
    /// `run` answers.
    fn only_answers(&self, project: &Project, function: Place, number: usize) -> bool;

    /// Every endpoint of a project, sorted by [`Endpoint::at`]. Rules wait for this, so it must
    /// not use `rayon`.
    fn endpoints(&self, project: &Project) -> Vec<Endpoint>;

    /// Whether a layer surely uses something with this name, such as `require_login` in
    /// `from_fn(require_login)`. A wrong yes hides an open address.
    fn is_behind(&self, project: &Project, layer: Place, wanted: &str) -> bool;

    /// Whether a function has an input with this type, such as `User`, so that nobody gets in
    /// without it. Here too, a wrong yes hides an open address.
    fn has_input(&self, project: &Project, function: Place, wanted: &str) -> bool;
}

/// What a visitor can choose.
#[derive(Clone, Debug, Default)]
pub struct Visitors {
    /// The inputs of functions and closures with it, whatever their types are.
    pub inputs: HashSet<Place>,
    /// The project's own types that are made from a request, by full name.
    pub types: HashMap<String, Maker>,
    /// Those that a function gets as `&Page`.
    pub lent_types: HashMap<String, Maker>,
}

/// The method that makes a value from a request, such as `from_request_parts`. `None` if we
/// do not see it.
type Maker = Option<Place>;

impl Visitors {
    /// What makes a type, if it is one of the project's own that are made from a request. A
    /// framework gives those away for good, so `&Page` is mostly no such input.
    pub fn maker(&self, ty: &str, is_owned: bool) -> Option<Maker> {
        let owned = self.types.get(ty).filter(|_| is_owned);
        owned.or_else(|| self.lent_types.get(ty)).copied()
    }

    /// Everything that makes a type.
    pub fn makers(&self) -> impl Iterator<Item = Place> {
        let all = self.types.values().chain(self.lent_types.values());
        all.copied().flatten()
    }
}

/// Something that answers the requests with one method at one address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// Where it is given to the router, such as `load` in `get(load)`. It is the function
    /// itself if we do not know who does that.
    pub at: Place,
    /// The functions and closures that can answer. Empty if we do not know.
    pub code: Vec<Place>,
    /// The method.
    pub method: HttpMethod,
    /// The whole address, with `{?}` for each part that we do not know.
    pub path: String,
    /// What is around it for sure, from the inside to the outside.
    pub layers: Vec<Place>,
    /// What is only sometimes around it, or what we do not know enough about.
    pub possible_layers: Vec<Place>,
    /// Where its server starts, or the last place that we know of.
    pub server: Place,
    /// Whether `server` is where the server starts.
    pub is_served: bool,
}

/// Stands for a part of an address, or of another text, that we do not know.
pub const UNKNOWN: &str = "{?}";

/// The method of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
#[allow(missing_docs, reason = "the names say it all")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Trace,
    Connect,
    /// It answers every method.
    Any,
    /// We do not know which one, or it is one like `PROPFIND`.
    Unknown,
}

impl HttpMethod {
    const NAMED: [(HttpMethod, &'static str); 9] = [
        (HttpMethod::Get, "get"),
        (HttpMethod::Post, "post"),
        (HttpMethod::Put, "put"),
        (HttpMethod::Patch, "patch"),
        (HttpMethod::Delete, "delete"),
        (HttpMethod::Head, "head"),
        (HttpMethod::Options, "options"),
        (HttpMethod::Trace, "trace"),
        (HttpMethod::Connect, "connect"),
    ];

    /// Whether a request with it should only read, by the rules of HTTP. That is so for
    /// `GET`, `HEAD`, `OPTIONS` and `TRACE`. Not for [`HttpMethod::Any`], and not if we do not
    /// know it.
    pub fn only_reads(self) -> bool {
        matches!(
            self,
            HttpMethod::Get | HttpMethod::Head | HttpMethod::Options | HttpMethod::Trace
        )
    }

    /// The method with this name, such as `get` or `GET`.
    pub fn named(name: &str) -> Option<Self> {
        let mut all = Self::NAMED.iter();
        let found = all.find(|(_, known)| known.eq_ignore_ascii_case(name));
        found.map(|&(method, _)| method)
    }
}

/// Such as `POST`. It is `ANY` or `?` if there is no such name.
impl fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = Self::NAMED.iter().find(|(method, _)| method == self);
        match (name, self) {
            (Some((_, name)), _) => f.pad(&name.to_uppercase()),
            (None, HttpMethod::Any) => f.pad("ANY"),
            (None, _) => f.pad("?"),
        }
    }
}
