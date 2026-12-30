use std::fmt;

use zeroday_ast::{Kind, Place};
use zeroday_flow::HttpMethod;

use crate::{Code, RuleRun};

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
    /// There is a `{?}` for each part that we do not know, and `/*` at the end stands for
    /// everything below it. If [`Endpoint::is_served`] is `false`, there can be more in front.
    pub fn path(self) -> &'a str {
        &self.found.path
    }

    /// The address without the names in it, such as `/users/{}` for `/users/{id}` and
    /// `/users/<name>`. A server cannot tell two endpoints apart if this is the same.
    pub fn pattern(self) -> String {
        let parts = self.path().split('/').map(|part| {
            let is_input = part.starts_with([':', '<', '{']) && !part.contains("{?}");
            if is_input { "{}" } else { part }
        });
        parts.collect::<Vec<_>>().join("/")
    }

    /// What is around it for sure, from the inside to the outside. Each is what a method such as
    /// `layer`, `route_layer`, `wrap`, `guard` or `with_state` gets, so `auth` for
    /// `.layer(auth)`. [`Code::parent`] is the call itself.
    ///
    /// In axum, a layer is only around what was added before it. In actix, rocket and salvo the
    /// order does not matter.
    pub fn layers(self) -> Vec<Code<'a>> {
        self.all(&self.found.layers)
    }

    /// What may be around it. We cannot tell for a layer in an `if` or behind a `#[cfg]`, and for
    /// a function of a library that gets the router and that we do not know.
    pub fn possible_layers(self) -> Vec<Code<'a>> {
        self.all(&self.found.possible_layers)
    }

    /// Whether one of the [`Endpoint::layers`] surely uses this function or type.
    ///
    /// It is found in `layer(from_fn(require_login))` and `wrap(Auth::new())`, and also if a
    /// variable or one of your functions gives the layer. Not in `option_layer(auth)` and the
    /// like, because then it is not always there.
    pub fn is_behind(self, name: &str) -> bool {
        let project = self.run.sources.project();
        let mut layers = self.found.layers.iter();
        layers.any(|&layer| zeroday_flow::is_behind(project, layer, name))
    }

    /// Whether the function that answers has an input with this type, so that nobody gets in
    /// without it. `Option<User>` does not count, and neither does `Json<User>`, because anybody
    /// can send one. It is `false` if we do not know the function.
    pub fn has_input(self, ty: &str) -> bool {
        let can_be_anybody = |code: Code| {
            matches!(
                code.name(),
                "Bytes"
                    | "Cbor"
                    | "Either"
                    | "Form"
                    | "Json"
                    | "LazyOption"
                    | "MsgPack"
                    | "Multipart"
                    | "MultipartForm"
                    | "Option"
                    | "Path"
                    | "Protobuf"
                    | "Query"
                    | "Result"
                    | "Vec"
                    | "Xml"
                    | "Yaml"
            )
        };
        let is_it = |code: Code| {
            let params = code.params().into_iter();
            let mut types = params.filter_map(|param| match *param.kind() {
                Kind::Param { ty, .. } => ty.map(|ty| param.at(ty)),
                _ => None,
            });
            types.any(|whole| {
                whole.inside().any(|code| {
                    let mut around = code.around().take_while(|code| whole.contains(*code));
                    code.is_surely_named(ty) && !around.any(can_be_anybody)
                })
            })
        };
        let handlers = self.handlers();
        !handlers.is_empty() && handlers.into_iter().all(is_it)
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
