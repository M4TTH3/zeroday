//! A `?`, a macro and a long call are several steps for us. A route still has one line for each,
//! and only lines that are written here.

use axum::extract::{Query, State};
use sqlx::PgPool;

pub async fn list(
    Query(p): Query<Params>, // route: sql-injection
    State(db): State<PgPool>,
) -> Result<Json<Vec<Post>>, Error> {
    let sort = first_word(&p.sort)?; // route: sql-injection
    ensure!(sort.len() < 20, "that is too long");
    let order = match p.is_down { // route: sql-injection
        true => format!("{sort} DESC"), // route: sql-injection
        false => String::new(),
    };
    let mut sql = vec!["SELECT * FROM posts ORDER BY".to_owned()];
    sql.extend([order]); // route: sql-injection
    let posts = sqlx::query_as(&sql.join(" ")) // expect: sql-injection
        .fetch_all(&db)
        .await?;
    Ok(Json(posts))
}

fn first_word(text: &str) -> Result<String, Error> { // route: sql-injection
    let word = text // route: sql-injection
        .split(' ')
        .next()
        .ok_or(Error::Missing)?;
    Ok(word.to_owned())
}
