//! A login only keeps others out if every request goes through it.

pub struct User;

pub async fn login(request: Request, next: Next) -> Response {
    next.run(request).await
}

async fn load() {}

async fn in_arc(_: Arc<User>) {}

async fn in_box(_: Box<User>) {}

async fn in_extension(_: Extension<User>) {}

async fn in_rc(_: Rc<User>) {}

async fn in_req_data(_: ReqData<User>) {}

// Anybody can send this.
async fn in_json(_: Json<User>) {}

pub fn inputs() {
    let all = Router::new()
        .route("/arc", get(in_arc)) // serves: GET /arc User
        .route("/box", get(in_box)) // serves: GET /box User
        .route("/extension", get(in_extension)) // serves: GET /extension User
        .route("/rc", get(in_rc)) // serves: GET /rc User
        .route("/req_data", get(in_req_data)) // serves: GET /req_data User
        .route("/json", get(in_json)); // serves: GET /json
    axum::serve(listener, all);
}

pub fn logins() {
    let all = Router::new()
        .merge(Router::new().route("/yes/0", get(load)).layer(login)) // serves: GET /yes/0 [login] login
        .merge(Router::new().route("/yes/1", get(load)).layer(from_fn(login))) // serves: GET /yes/1 [from_fn(login)] login
        .merge(Router::new().route("/yes/2", get(load)).layer(from_fn_with_state(app, login))) // serves: GET /yes/2 [from_fn_with_state(app, login)] login
        .merge(Router::new().route("/yes/3", get(load)).layer(map_request(app, login))) // serves: GET /yes/3 [map_request(app, login)] login
        .merge(Router::new().route("/yes/4", get(load)).layer(guarded(login))) // serves: GET /yes/4 [guarded(login)] login
        .merge(Router::new().route("/yes/5", get(load)).layer(Stack::new(log, login))) // serves: GET /yes/5 [Stack::new(log, login)] login
        .merge(Router::new().route("/yes/6", get(load)).layer(Guarded::new(login).build())) // serves: GET /yes/6 [Guarded::new(login).build()] login
        .merge(Router::new().route("/yes/7", get(load)).layer(Guarded::new(login).finish())); // serves: GET /yes/7 [Guarded::new(login).finish()] login
    axum::serve(listener, all);
}

/// The names say that this is only so for some requests.
pub fn sometimes() {
    let all = Router::new()
        .merge(Router::new().route("/allow", get(load)).layer(allow_layer(login))) // serves: GET /allow [allow_layer(login)]
        .merge(Router::new().route("/condition", get(load)).layer(condition_layer(login))) // serves: GET /condition [condition_layer(login)]
        .merge(Router::new().route("/conditional", get(load)).layer(conditional_layer(login))) // serves: GET /conditional [conditional_layer(login)]
        .merge(Router::new().route("/either", get(load)).layer(either_layer(login))) // serves: GET /either [either_layer(login)]
        .merge(Router::new().route("/except", get(load)).layer(except_layer(login))) // serves: GET /except [except_layer(login)]
        .merge(Router::new().route("/filter", get(load)).layer(filter_layer(login))) // serves: GET /filter [filter_layer(login)]
        .merge(Router::new().route("/if", get(load)).layer(if_layer(login))) // serves: GET /if [if_layer(login)]
        .merge(Router::new().route("/ignore", get(load)).layer(ignore_layer(login))) // serves: GET /ignore [ignore_layer(login)]
        .merge(Router::new().route("/maybe", get(load)).layer(maybe_layer(login))) // serves: GET /maybe [maybe_layer(login)]
        .merge(Router::new().route("/option", get(load)).layer(option_layer(login))) // serves: GET /option [option_layer(login)]
        .merge(Router::new().route("/optional", get(load)).layer(optional_layer(login))) // serves: GET /optional [optional_layer(login)]
        .merge(Router::new().route("/or", get(load)).layer(or_layer(login))) // serves: GET /or [or_layer(login)]
        .merge(Router::new().route("/public", get(load)).layer(public_layer(login))) // serves: GET /public [public_layer(login)]
        .merge(Router::new().route("/skip", get(load)).layer(skip_layer(login))) // serves: GET /skip [skip_layer(login)]
        .merge(Router::new().route("/sometimes", get(load)).layer(sometimes_layer(login))) // serves: GET /sometimes [sometimes_layer(login)]
        .merge(Router::new().route("/then", get(load)).layer(then_layer(login))) // serves: GET /then [then_layer(login)]
        .merge(Router::new().route("/unless", get(load)).layer(unless_layer(login))) // serves: GET /unless [unless_layer(login)]
        .merge(Router::new().route("/when", get(load)).layer(when_layer(login))); // serves: GET /when [when_layer(login)]
    axum::serve(listener, all);
}

/// The login is only data for other code.
pub fn data() {
    let all = Router::new()
        .merge(Router::new().route("/data", get(load)).layer(with_data(login))) // serves: GET /data [with_data(login)]
        .merge(Router::new().route("/extension", get(load)).layer(with_extension(login))) // serves: GET /extension [with_extension(login)]
        .merge(Router::new().route("/state", get(load)).layer(with_state(login))) // serves: GET /state [with_state(login)]
        .merge(Router::new().route("/as_add_extension", get(load)).add_extension(login)) // serves: GET /as_add_extension [login]
        .merge(Router::new().route("/as_app_data", get(load)).app_data(login)) // serves: GET /as_app_data [login]
        .merge(Router::new().route("/as_data", get(load)).data(login)) // serves: GET /as_data [login]
        .merge(Router::new().route("/as_manage", get(load)).manage(login)) // serves: GET /as_manage [login]
        .merge(Router::new().route("/as_with_state", get(load)).with_state(login)); // serves: GET /as_with_state [login]
    axum::serve(listener, all);
}
