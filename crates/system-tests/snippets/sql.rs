//@ bug s1
async fn search(Query(p): Query<Params>, db: Db) -> Rows {
    let q = format!("SELECT * FROM users WHERE name = '{}'", p.name);
    sqlx::query(&q).fetch_all(&db).await
}

//@ bug s2
async fn create(Json(body): Json<NewTag>, db: Db) -> Rows {
    let label = body.label;
    let q = format!("INSERT INTO tags (label) VALUES ('{label}')");
    sqlx::query(&q).execute(&db).await
}

//@ bug s3
async fn list(Query(p): Query<Params>, db: Db) -> Rows {
    let q = format!("SELECT * FROM posts ORDER BY {}", p.sort);
    sqlx::query(&q).fetch_all(&db).await
}

//@ bug s4
async fn search(Query(p): Query<Params>, db: Db) -> Rows {
    let term = p.term.trim().to_lowercase();
    let clause = format!("title LIKE '%{term}%'");
    let q = format!("SELECT * FROM posts WHERE {clause} LIMIT 20");
    sqlx::query(&q).fetch_all(&db).await
}

//@ bug s5
async fn find(Query(p): Query<Params>, db: Db) -> Rows {
    if p.email.len() > 254 { return Rows::empty(); }
    let q = format!("SELECT id FROM users WHERE email = '{}'", p.email);
    sqlx::query(&q).fetch_all(&db).await
}

//@ bug s6
async fn report(Query(p): Query<Params>, db: Db) -> Rows {
    let q = format!("SELECT {} FROM sales WHERE region = $1", p.column);
    sqlx::query(&q).bind(p.region).fetch_all(&db).await
}

//@ safe s7
const TABLE: &str = "users";
async fn count(db: Db) -> Rows {
    let q = format!("SELECT COUNT(*) FROM {TABLE}");
    sqlx::query(&q).fetch_one(&db).await
}

//@ safe s8
async fn by_id(Path(id): Path<u64>, db: Db) -> Rows {
    let q = format!("SELECT * FROM users WHERE id = {id}");
    sqlx::query(&q).fetch_one(&db).await
}

//@ safe s9
async fn search(Query(p): Query<Params>, db: Db) -> Rows {
    let q = format!("SELECT * FROM {} WHERE name = $1", USERS_TABLE);
    sqlx::query(&q).bind(p.name).fetch_all(&db).await
}

//@ safe s10
async fn list(Query(p): Query<Params>, db: Db) -> Rows {
    let column = match p.sort.as_str() { "new" => "created_at", "top" => "score", _ => "id" };
    let q = format!("SELECT * FROM posts ORDER BY {column}");
    sqlx::query(&q).fetch_all(&db).await
}

//@ safe s11
async fn list(Query(p): Query<Params>, db: Db) -> Result<Rows, Error> {
    if !["id", "score"].contains(&p.sort.as_str()) { return Err(Error::BadSort); }
    let q = format!("SELECT * FROM posts ORDER BY {}", p.sort);
    sqlx::query(&q).fetch_all(&db).await
}

//@ safe s12
async fn many(Json(ids): Json<Vec<String>>, db: Db) -> Rows {
    let marks = vec!["?"; ids.len()].join(",");
    let q = format!("SELECT * FROM posts WHERE id IN ({marks})");
    let mut query = sqlx::query(&q);
    for id in &ids { query = query.bind(id); }
    query.fetch_all(&db).await
}

//@ safe s13
async fn page(Query(p): Query<Params>, db: Db) -> Rows {
    let page: u32 = p.page.parse().unwrap_or(0);
    let q = format!("SELECT * FROM posts LIMIT 20 OFFSET {}", page * 20);
    sqlx::query(&q).fetch_all(&db).await
}
