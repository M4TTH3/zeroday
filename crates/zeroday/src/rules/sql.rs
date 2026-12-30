use zeroday_sdk::{
    Example, Findings, Plugin, ProjectCx, Taint, call, parse_to_number, web_request_params,
};

/// Reports text from a request that becomes part of a SQL command, in sqlx,
/// diesel, rusqlite and others. The visitor can then read or change any data.
///
/// To fix it, use a placeholder such as `$1` and `.bind(..)`. For the name of a
/// column, allow only names from a fixed list.
pub struct SqlInjection;

const FIXED_LIST: &str = "Is every value that is placed inside the SQL string safe there? Each of \
                          these is enough: it is a constant written in the code, the function \
                          stops if it is not in a list of allowed values or of names from the \
                          database, it is a number, a hash, hex or base64, the function stops for \
                          all but harmless letters, or it stands in quotes and every such quote in \
                          it was doubled. To escape a value that stands without quotes, to remove \
                          a few words, or to check another variable is not enough.";

impl Plugin for SqlInjection {
    fn id(&self) -> &'static str {
        "sql-injection"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let sql = Taint::new()
            .source(web_request_params())
            .sink(call("sqlx::query").arg(0))
            .cleaned_by(parse_to_number())
            .cleaned_by(call("sql_builder::quote"))
            .cleaned_by(call("sql_builder::prelude::quote"))
            .cleaned_by(call("pg_escape::quote_identifier"))
            .cleaned_by(call("pg_escape::quote_literal"))
            .cleaned_by(call("postgres_protocol::escape::escape_identifier"))
            .cleaned_by(call("postgres_protocol::escape::escape_literal"))
            // After `--`, the rest is a comment.
            .safe_letters("_");
        for route in cx.taint(sql.names_so_far_are_from_libraries()) {
            out.report_route(&route, "text from a request becomes part of a SQL command")
                .dismiss_if_yes("fixed_list", FIXED_LIST);
        }
    }

    fn examples(&self) -> Vec<Example> {
        let bug = |code| Example::bug("fixed_list", code);
        let safe = |code| Example::safe("fixed_list", code);
        vec![
            bug(r#"
async fn search(Query(p): Query<Params>, db: Db) -> Rows {
    let q = format!("SELECT * FROM users WHERE name = '{}'", p.name);
    sqlx::query(&q).fetch_all(&db).await
}"#),
            bug(r#"
async fn create(Json(body): Json<NewTag>, db: Db) -> Rows {
    let label = body.label;
    let q = format!("INSERT INTO tags (label) VALUES ('{label}')");
    sqlx::query(&q).execute(&db).await
}"#),
            bug(r#"
async fn list(Query(p): Query<Params>, db: Db) -> Rows {
    let q = format!("SELECT * FROM posts ORDER BY {}", p.sort);
    sqlx::query(&q).fetch_all(&db).await
}"#),
            bug(r#"
async fn find(Query(p): Query<Params>, db: Db) -> Rows {
    if p.email.len() > 254 { return Rows::empty(); }
    let q = format!("SELECT id FROM users WHERE email = '{}'", p.email);
    sqlx::query(&q).fetch_all(&db).await
}"#),
            // The other value uses a placeholder.
            bug(r#"
async fn report(Query(p): Query<Params>, db: Db) -> Rows {
    let q = format!("SELECT {} FROM sales WHERE region = $1", p.column);
    sqlx::query(&q).bind(p.region).fetch_all(&db).await
}"#),
            // The list does not stop anything.
            bug(r#"
async fn list(Query(p): Query<Params>, db: Db) -> Rows {
    if !["id", "score"].contains(&p.sort.as_str()) { warn!("unusual sort: {}", p.sort); }
    let q = format!("SELECT * FROM posts ORDER BY {}", p.sort);
    sqlx::query(&q).fetch_all(&db).await
}"#),
            // Only one of the two is checked.
            bug(r#"
async fn list(Query(p): Query<Params>, db: Db) -> Result<Rows, Error> {
    if !["id", "score"].contains(&p.sort.as_str()) { return Err(Error::BadSort); }
    let q = format!("SELECT * FROM posts WHERE tag = '{}' ORDER BY {}", p.tag, p.sort);
    sqlx::query(&q).fetch_all(&db).await
}"#),
            bug(r#"
async fn export(Query(p): Query<Params>, db: Db) -> Rows {
    let mut q = String::from("SELECT * FROM orders");
    if let Some(city) = p.city {
        q.push_str(" WHERE city = '");
        q.push_str(&city);
        q.push('\'');
    }
    sqlx::query(&q).fetch_all(&db).await
}"#),
            bug(r#"
async fn search(Query(p): Query<Params>, db: Db) -> Rows {
    let filter = like("title", &p.term);
    sqlx::query(&format!("SELECT * FROM posts WHERE {filter}")).fetch_all(&db).await
}
fn like(column: &str, term: &str) -> String {
    format!("{column} LIKE '%{}%'", term.trim().to_lowercase())
}"#),
            bug(r#"
async fn delete(Path(name): Path<String>, db: Db) -> Status {
    run(&db, &format!("DELETE FROM files WHERE name = '{name}'")).await
}
async fn run(db: &Db, command: &str) -> Status {
    info!("running {command}");
    sqlx::query(command).execute(db).await.into()
}"#),
            safe(
                r#"
async fn list(Query(p): Query<Params>, db: Db) -> Result<Rows, Error> {
    if !["id", "score"].iter().any(|name| *name == p.sort) { return Err(Error::BadSort); }
    let q = format!("SELECT * FROM posts ORDER BY {}", p.sort);
    sqlx::query(&q).fetch_all(&db).await
}"#,
            ),
            safe(
                r#"
const COLUMNS: [&str; 3] = ["created_at", "id", "name"];
async fn users(Query(p): Query<Params>, db: Db) -> Result<Rows, Error> {
    let column = p.order_by.unwrap_or_default();
    if COLUMNS.binary_search(&column.as_str()).is_err() { return Err(Error::BadRequest); }
    let q = format!("SELECT * FROM users ORDER BY {column} LIMIT 50");
    sqlx::query(&q).fetch_all(&db).await
}"#,
            ),
            safe(
                r#"
async fn list(Query(p): Query<Params>, db: Db) -> Result<Rows, Error> {
    sqlx::query(&sorted(&p.order)?).fetch_all(&db).await
}
fn sorted(order: &str) -> Result<String, Error> {
    if !(order.eq_ignore_ascii_case("asc") || order.eq_ignore_ascii_case("desc")) {
        return Err(Error::BadOrder);
    }
    Ok(format!("SELECT * FROM posts ORDER BY id {order}"))
}"#,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(SqlInjection).examples_fit();
    }

    #[test]
    fn placeholders_and_numbers_are_fine() {
        let code = r#"
            async fn f(Path(id): Path<u32>, Query(p): Query<Params>, db: Db) {
                sqlx::query("SELECT * FROM users WHERE name = $1").bind(p.name);
                sqlx::query(&format!("SELECT * FROM users WHERE id = {id}"));
                let page: u32 = p.page.parse().unwrap_or(0);
                sqlx::query(&format!("SELECT * FROM users OFFSET {}", page * 20));
            }"#;
        check(SqlInjection).file("src/lib.rs", code).finds(0);
    }

    #[test]
    fn other_libraries_are_known() {
        let code = r#"
            use rusqlite::Connection;
            fn f(db: &Connection, Query(p): Query<Params>) {
                db.execute(&p.name, []);
                diesel::sql_query(&p.name);
            }"#;
        check(SqlInjection).file("src/lib.rs", code).finds(2);
    }
}
