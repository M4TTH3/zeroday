use warp::Filter;

fn login() -> impl Filter {
    warp::header("key").and_then(check)
}

fn with_db(db: Db) -> impl Filter {
    warp::any().map(move || db.clone())
}

async fn load(id: String, table: String) {
    sqlx::query(&format!("SELECT {id}")).execute(&db()).await; // expect: sql-injection
    sqlx::query(&format!("SELECT {table}")).execute(&db()).await;
}

async fn save(all: Form, one: Extension<Form>, two: Data<Form>, three: State<Form>) {
    sqlx::query(&format!("DELETE {all}")).execute(&db()).await; // expect: sql-injection
    sqlx::query(&format!("DELETE {one}")).execute(&db()).await;
    sqlx::query(&format!("DELETE {two}")).execute(&db()).await;
    sqlx::query(&format!("DELETE {three}")).execute(&db()).await;
}

async fn find(app: Arc<String>, sort: String) {
    sqlx::query(&format!("SELECT {app}")).execute(&db()).await;
    sqlx::query(&format!("SELECT {sort}")).execute(&db()).await; // expect: sql-injection
}

pub async fn run(db: Db) {
    let one = warp::path!("users" / String).and(warp::get()).and(with_db(db)).and_then(load); // serves: GET /users/{} [with_db(db), log]
    let add = warp::path("users").and(warp::post()).and(login()).and(warp::body::form()).then(save); // serves: POST /users [login(), log] login
    let files = warp::path("static").and(warp::fs::dir("public")); // serves: GET /static/* [log]
    let page = warp::path::end().and(warp::fs::file("index.html")); // serves: GET / [log]
    let by_id = warp::path("ids").and(warp::path::param()).map(|id| id); // serves: ANY /ids/{} [log]
    let rest = warp::path("all").and(warp::path::tail()).map(|rest| rest); // serves: ANY /all/* [log]
    let app = warp::path("app").and(with_app()).and(warp::query()).and_then(find); // serves: ANY /app [with_app(), log]
    let inner = warp::path("v1").and(warp::path("a").map(|| "a")); // serves: ANY /v1/a [log]
    let all = one.or(add).unify().or(files).or(page).or(by_id).or(rest).or(inner).or(app).with(log).recover(wrong);
    warp::serve(all).run(([127, 0, 0, 1], 80)).await;
}
