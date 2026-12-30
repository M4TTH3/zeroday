use std::fmt;

use zeroday_ast::{Kind, Place};
use zeroday_flow::HttpMethod;

use crate::{Code, RuleRun, UNKNOWN};

/// Something that answers the requests with one method at one address of a web server. You get
/// them from [`ProjectCx::endpoints`](crate::ProjectCx::endpoints).
///
/// `get(load).post(save)` has two, and so has a router that is used at two addresses.
///
/// Printed, it looks like `POST /api/users`.
#[derive(Clone, Copy)]
pub struct Endpoint<'a> {
    run: &'a RuleRun<'a>,
    found: &'a zeroday_flow::Endpoint,
}

impl<'a> Endpoint<'a> {
    pub(crate) fn new(run: &'a RuleRun<'a>, found: &'a zeroday_flow::Endpoint) -> Self {
        Endpoint { run, found }
    }

    fn all(self, places: &[Place]) -> Vec<Code<'a>> {
        let places = places.iter();
        places.map(|&at| Code::new(self.run, at)).collect()
    }

    /// Where it is given to the router, such as `save` in `post(save)`. This is a good place
    /// for a finding. For a function with `#[post("/users")]` that we see in no router, it is the
    /// function.
    pub fn code(self) -> Code<'a> {
        Code::new(self.run, self.found.at)
    }

    /// The function or closure that answers. Empty if we do not know it, for example because it
    /// is from a library. There can be several, such as one for each `#[cfg]`.
    pub fn handlers(self) -> Vec<Code<'a>> {
        self.all(&self.found.code)
    }

    /// The method, such as [`HttpMethod::Post`].
    pub fn method(self) -> HttpMethod {
        self.found.method
    }

    /// The whole address as it is written in the code, such as `/api/users/{id}`, also if the
    /// parts of it are in different functions.
    ///
    /// There is an [`UNKNOWN`], which is `{?}`, for each part that we do not know, and `/*` at the end stands for
    /// everything below it. If [`Endpoint::is_served`] is `false`, there can be more in front.
    pub fn path(self) -> &'a str {
        &self.found.path
    }

    /// The address without the names in it, such as `/users/{}` for `/users/{id}` and
    /// `/users/<name>`. A server cannot tell two endpoints apart if this is the same.
    pub fn pattern(self) -> String {
        let parts = self.path().split('/').map(|part| {
            let is_input = part.starts_with([':', '<', '{']) && !part.contains(UNKNOWN);
            if is_input { "{}" } else { part }
        });
        parts.collect::<Vec<_>>().join("/")
    }

    /// What is around it for sure, from the inside to the outside. Each is what a method such as
    /// `layer`, `route_layer`, `wrap`, `guard` or `with_state` gets, so `auth` for
    /// `.layer(auth)`. [`Code::parent`] is the call itself.
    ///
    /// In axum, warp and poem, a layer is only around what was added before it. In actix, rocket
    /// and salvo the order does not matter.
    pub fn layers(self) -> Vec<Code<'a>> {
        self.all(&self.found.layers)
    }

    /// What may be around it. We cannot tell for a layer in an `if` or behind a `#[cfg]`, and for
    /// a function of a library that gets the router and that we do not know. If nobody calls
    /// `fn add(scope: Scope) -> Scope`, the `scope` counts too. There are at most 100.
    pub fn possible_layers(self) -> Vec<Code<'a>> {
        self.all(&self.found.possible_layers)
    }

    /// Whether every request goes through this function or type first, because it is one of the
    /// [`Endpoint::layers`].
    ///
    /// It is found in `layer(from_fn(require_login))` and `wrap(Auth::new())`, and also if a
    /// variable or one of your functions gives the layer. We do not look at what it does there.
    ///
    /// It is `false` if the layer is not always used, as in `option_layer(auth)`, or if it is
    /// only data for others, as in `with_state(auth)` and `Extension(auth)`. We also do not
    /// know what a method of a library does, so `auth.unless("/open")` and `Auth::new().realm("a")`
    /// do not count. If that is fine, ask for the method: `is_behind("lib::Auth::realm")`.
    pub fn is_behind(self, name: &str) -> bool {
        self.run.check_name("is_behind", name);
        let project = self.run.sources.project();
        let mut layers = self.found.layers.iter();
        layers.any(|&layer| zeroday_flow::is_behind(project, layer, name))
    }

    /// Whether the function that answers has an input with this type, so that nobody gets in
    /// without it. It is `false` if we do not know the function.
    ///
    /// The type also counts behind a reference, as a part of a tuple, and in `Extension`,
    /// `ReqData`, `Arc`, `Box` or `Rc`. Not in anything else: anybody can send a `Json<User>`,
    /// and `State<Repo<User>>` only knows the users. If you have such a type yourself, ask for
    /// it by its own name.
    pub fn has_input(self, ty: &str) -> bool {
        self.run.check_name("has_input", ty);
        let is_it = |param: Code<'a>| {
            let Kind::Param {
                ty: Some(whole), ..
            } = *param.kind()
            else {
                return false;
            };
            let mut todo = vec![param.at(whole)];
            while let Some(code) = todo.pop() {
                if code.is_surely_named(ty) {
                    return true;
                }
                match code.kind() {
                    Kind::NamedType { types, .. }
                        if matches!(
                            code.name(),
                            "Arc" | "Box" | "Extension" | "Rc" | "ReqData"
                        ) =>
                    {
                        todo.extend(types.iter().map(|&node| code.at(node)));
                    }
                    Kind::Other {
                        name: "tuple_type",
                        children,
                    } => todo.extend(children.iter().map(|&node| code.at(node))),
                    _ => {}
                }
            }
            false
        };
        let handlers = self.handlers();
        let has_it = |handler: Code<'a>| handler.params().into_iter().any(is_it);
        !handlers.is_empty() && handlers.into_iter().all(has_it)
    }

    /// The code that starts its server, such as `axum::serve(listener, app)`. If we do not find
    /// that, it is the last place where we saw the router. Two endpoints with the same one are in
    /// the same server.
    pub fn server(self) -> Code<'a> {
        Code::new(self.run, self.found.server)
    }

    /// Whether [`Endpoint::server`] is where the server starts. Otherwise there can be more in
    /// front of the address, and more layers. That is so for a router that a library gives
    /// to others, or that nobody uses.
    pub fn is_served(self) -> bool {
        self.found.is_served
    }
}

impl fmt::Display for Endpoint<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.method(), self.path())
    }
}

impl fmt::Debug for Endpoint<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self} at {:?}", self.code())
    }
}
