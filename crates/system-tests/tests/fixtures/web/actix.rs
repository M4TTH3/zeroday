use actix_web::web::{self, ReqData};
use actix_web::{App, FromRequest, HttpServer, get, guard, post, routes};

pub struct User;

pub struct Page {
    sort: String,
}

impl FromRequest for Page {
    fn from_request(request: &HttpRequest, _: &mut Payload) -> Self::Future {
        ready(Ok(Page { sort: request.query_string().to_owned() }))
    }
}

#[get("/users/{id}")]
async fn load() {}

#[post("/users", wrap = "Login")]
async fn save(name: String) {
    sqlx::query(&format!("DELETE {name}")).execute(&db()).await; // expect: sql-injection
}

#[routes]
#[put("/a")]
#[patch("/b")]
async fn both(name: String) { // serves: PUT /a unserved; PATCH /b unserved
    sqlx::query(&format!("DELETE {name}")).execute(&db()).await; // expect: sql-injection
}

async fn list(page: Page) {
    sqlx::query(&format!("SELECT {}", page.sort)).execute(&db()).await; // expect: sql-injection
}

async fn mine(_: ReqData<User>) {}

#[route("/many", method = "GET", method = "HEAD", guard = "Inside")]
async fn many() {}

fn config(config: &mut web::ServiceConfig) {
    config.service(web::resource("/list").wrap(Login).route(web::get().to(list))); // serves: GET /api/list [Login, log]
    config.service(services![load, save]); // serves: GET /api/users/{id} [log]; POST /api/users [wrap = "Login", log]
}

pub async fn run() {
    HttpServer::new(move || {
        App::new()
            .service(web::scope("/api").configure(config))
            .service(web::scope("/mine").guard(guard::Delete()).default_service(web::to(mine))) // serves: DELETE /mine/* [guard::Delete(), log] User
            .route("/old", web::route().method(Method::PUT).to(mine)) // serves: PUT /old [log] User
            .route("/put", web::route().guard(guard::Method(Method::PUT)).to(mine)) // serves: PUT /put [guard::Method(Method::PUT), log] User
            .route("/other", web::route().guard(guard::Not(guard::Get())).to(mine)) // serves: ANY /other [guard::Not(guard::Get()), log] User
            .service(many) // serves: GET /many [guard = "Inside", log]; HEAD /many [guard = "Inside", log]
            .service(Files::new("/files", "public")) // serves: ? /files/* [log]
            .service(web::redirect("/a", "/b")) // serves: ? /a [log]
            .wrap(log)
    })
    .run()
    .await;
}
