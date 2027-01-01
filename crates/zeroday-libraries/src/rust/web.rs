//! Web frameworks such as axum, actix, rocket, warp, poem and salvo, all together.
//!
//! `endpoints` finds each function that answers requests, with its address and what is around it.
//! `handlers` knows which code is given to a server, and `visitors` uses that too. `routers`
//! follows a router from there to the outside, and `outside` puts together what is on the way.
//! `behind` tells whether a layer is a login. `chains` reads what a router already has,
//! `own_routes` the methods of a project that add a route, `addresses` a text such as
//! `"/users/{id}"`, and `warp` its filters. All of them go by what `names` says.
//!
//! `library` has what the engine asks about them, by the last names.

use zeroday_ast::{
    CallFact, Endpoint, Facts, Framework, Library, PackageFact, Passes, Place, Project, TypeFact,
    Visitors, is, passes,
};

mod addresses;
mod behind;
mod chains;
mod endpoints;
mod handlers;
mod names;
mod outside;
mod own_routes;
mod routers;
mod visitors;
mod warp;

pub fn library() -> Library {
    Library::rust("web")
        .framework(&Web)
        .named(
            &["app_data"],
            passes(Passes::Nothing).and(is(&[CallFact::ByType])),
        )
        .named(&["extensions", "extensions_mut"], passes(Passes::Nothing))
        .named(
            &[
                "into_temp_path",
                "make_service_fn",
                "serve_connection",
                "serve_connection_with_upgrades",
                "service_fn",
            ],
            passes(Passes::Nothing).and(is(&[CallFact::OfServers])),
        )
        .named(
            &["build_http", "finish", "new_agent"],
            is(&[CallFact::Built]),
        )
        .named(&["call", "oneshot"], is(&[CallFact::OfServers]))
        .named(
            &["into_response", "into_response_parts", "respond_to"],
            is(&[CallFact::Answer]),
        )
        .named(
            &[
                "data",
                "data_opt",
                "data_unchecked",
                "obtain",
                "obtain_mut",
                "state",
                "try_state",
            ],
            is(&[CallFact::ByType]),
        )
        .named(&["rocket"], is(&[CallFact::OfServer]))
        .named(
            &[
                "fallback_service",
                "merge",
                "nest",
                "nest_service",
                "route_service",
            ],
            is(&[CallFact::TakesRouter]),
        )
        // What a visitor sent.
        .types(
            &[
                "AlbTargetGroupRequest",
                "ApiGatewayCustomAuthorizerRequest",
                "ApiGatewayCustomAuthorizerRequestTypeRequest",
                "ApiGatewayProxyRequest",
                "ApiGatewayV2CustomAuthorizerV1Request",
                "ApiGatewayV2CustomAuthorizerV2Request",
                "ApiGatewayV2httpRequest",
                "ApiGatewayWebsocketProxyRequest",
                "AppSyncRequest",
                "BaseMultipart",
                "BasicAuth",
                "BearerAuth",
                "BodyStream",
                "Bytes",
                "CookieJar",
                "CookieParam",
                "Cookies",
                "Form",
                "FormBody",
                "FormFile",
                "FormFiles",
                "HeaderMap",
                "HeaderParam",
                "Host",
                "HttpRequest",
                "IncomingRequest",
                "Json",
                "JsonBody",
                "JsonDeserializer",
                "JsonLines",
                "LambdaEvent",
                "LambdaFunctionUrlRequest",
                "Multipart",
                "MultipartBody",
                "MultipartForm",
                "OptionalPath",
                "OptionalQuery",
                "OriginalUri",
                "Parts",
                "Path",
                "PathParam",
                "Payload",
                "Protobuf",
                "QsForm",
                "QsQuery",
                "Query",
                "QueryParam",
                "RawForm",
                "RawPathParams",
                "RawQuery",
                "RawRequest",
                "Request",
                "RequestParts",
                "RouteContext",
                "ServiceRequest",
                "StaticFileRequest",
                "TypedBody",
                "TypedHeader",
                "TypedMultipart",
                "UntypedBody",
                "Uri",
                "UrlEncodedForm",
                "WebSocket",
            ],
            TypeFact::Request,
        )
        .types(
            &[
                "Base64",
                "Binary",
                "Cbor",
                "ConnectionInfo",
                "Message",
                "MsgPack",
                "Params",
                "PlainText",
                "Sonic",
                "Toml",
                "Xml",
                "Yaml",
            ],
            TypeFact::OftenOwn,
        )
        .types(
            &[
                "actix_web::..::Header",
                "dropshot::..::Header",
                "dropshot::..::StreamingBody",
                "gotham::..::State",
                "pingora::..::RequestHeader",
                "pingora::..::ServerSession",
                "pingora::..::Session",
                "pingora_core::..::ServerSession",
                "pingora_http::..::RequestHeader",
                "pingora_proxy::..::Session",
                "poem_openapi::..::Cookie",
                "poem_openapi::..::Header",
                "rocket::..::Data",
                "rocket::..::Origin",
                "rocket_http::..::Origin",
                "socketioxide::..::Data",
                "socketioxide::..::TryData",
                "trillium::..::Conn",
                "trillium_api::..::Body",
                "trillium_http::..::Conn",
                "viz::..::Header",
                "viz_core::..::Header",
            ],
            TypeFact::OnlyThere,
        )
        .types(&["Form", "Json", "Path", "Query"], TypeFact::OneValue)
        .types(&["jsonwebtoken::TokenData"], TypeFact::Sent)
        .types(
            &[
                "CookieParam",
                "Form",
                "FormBody",
                "Header",
                "HeaderParam",
                "Json",
                "JsonBody",
                "Params",
                "Path",
                "PathParam",
                "Query",
                "QueryParam",
                "TypedBody",
            ],
            TypeFact::NoTextIfInside,
        )
        // What the server itself has.
        .types(&["Data", "Extension", "State"], TypeFact::OfServer)
        .methods(
            &["..::Depot"],
            &["obtain", "obtain_mut"],
            is(&[CallFact::OfServer]),
        )
        // An `impl Service<Request<Body>>` answers requests, a `Response<Bytes>` is an answer, and
        // only clients have an `impl tonic::IntoRequest<User>`.
        .types(
            &[
                "Endpoint",
                "Handler",
                "HttpService",
                "IntoRequest",
                "IntoStreamingRequest",
                "Layer",
                "MakeService",
                "Response",
                "Service",
            ],
            TypeFact::NoRequest,
        )
        .types(
            &[
                "actix_web::App",
                "actix_web::Scope",
                "actix_web::web::ServiceConfig",
                "axum::Router",
                "salvo::Router",
                "salvo::prelude::Router",
                "salvo::routing::Router",
                "tonic::service::Routes",
                "tonic::service::RoutesBuilder",
                "tonic::transport::Server",
                "tonic::transport::server::Router",
                "tower::ServiceBuilder",
                "tower_http::trace::TraceLayer",
            ],
            TypeFact::HoldsHandlers,
        )
        .types(&["tonic::..::Request"], TypeFact::ForServers)
        .methods(&["..::*::Next"], &["call", "run"], is(&[CallFact::Asks]))
        .calls(&["..::axum"], &["serve"], is(&[CallFact::Middleware]))
        .calls(
            &["..::InterceptedService"],
            &["new"],
            is(&[CallFact::Middleware]),
        )
        .named(&["with_interceptor"], is(&[CallFact::Middleware]))
        .calls(
            &["..::middleware"],
            &[
                "from_extractor",
                "from_extractor_with_state",
                "from_fn",
                "from_fn_with_state",
                "map_request",
                "map_request_with_state",
                "map_response",
                "map_response_with_state",
            ],
            is(&[CallFact::Middleware]),
        )
        .opened_by(&["Data"], &["0", "get_ref"])
        .opened_by(&["Extension", "Form", "Json", "Path", "Query"], &["0"])
        .opened_by(&["Request", "Response"], &["get_ref"])
        .opened_by(&["State"], &["0", "inner"])
        .packages(
            &[
                "actix_http",
                "actix_multipart",
                "actix_web",
                "actix_web_actors",
                "actix_web_httpauth",
                "actix_web_lab",
                "actix_web_validator",
                "actix_ws",
                "aws_lambda_events",
                "axum",
                "axum_core",
                "axum_extra",
                "axum_jsonschema",
                "axum_serde",
                "axum_typed_multipart",
                "dropshot",
                "fastly",
                "garde_actix_web",
                "gotham",
                "http",
                "hyper",
                "iron",
                "jsonrpc_core",
                "jsonrpsee",
                "jsonrpsee_core",
                "jsonrpsee_types",
                "lambda_http",
                "lambda_runtime",
                "multer",
                "multipart",
                "nickel",
                "ntex",
                "pingora",
                "pingora_core",
                "pingora_http",
                "pingora_proxy",
                "poem",
                "poem_grpc",
                "poem_openapi",
                "rocket",
                "rocket_http",
                "rocket_ws",
                "rouille",
                "salvo",
                "salvo_core",
                "salvo_extra",
                "salvo_oapi",
                "serde_qs",
                "socketioxide",
                "spin_sdk",
                "tide",
                "tide_websockets",
                "tiny_http",
                "tonic",
                "tower_cookies",
                "trillium",
                "trillium_api",
                "trillium_http",
                "vercel_runtime",
                "viz",
                "viz_core",
                "warp",
                "web",
                "worker",
            ],
            PackageFact::Web,
        )
        .packages(&["pingora*"], PackageFact::ForServers)
        .calls(
            &["..::middleware"],
            &[
                "from_extractor_with_state",
                "from_fn_with_state",
                "map_request_with_state",
                "map_response_with_state",
            ],
            is(&[CallFact::GivesState]),
        )
        .types(&["State"], TypeFact::State)
        .types(&["..::headers::.."], TypeFact::NoClient)
}

/// All of them, since they have most names in common.
#[derive(Debug)]
struct Web;

impl Framework for Web {
    fn visitors(&self, project: &Project, is_about_paths: bool) -> Visitors {
        visitors::find(project, is_about_paths)
    }

    fn answers_requests(&self, project: &Project, function: Place) -> bool {
        handlers::answers_requests(project.file(function.file), function.node)
    }

    fn takes_a_handler(&self, project: &Project, call: Place) -> bool {
        own_routes::takes_a_handler(project, call)
    }

    fn only_answers(&self, project: &Project, function: Place, number: usize) -> bool {
        own_routes::only_answers(project, function, number)
    }

    fn endpoints(&self, project: &Project) -> Vec<Endpoint> {
        endpoints::find(project)
    }

    fn is_behind(&self, project: &Project, layer: Place, wanted: &str) -> bool {
        behind::is_behind(project, layer, wanted)
    }

    fn has_input(&self, project: &Project, function: Place, wanted: &str) -> bool {
        behind::has_input(project, function, wanted)
    }
}
