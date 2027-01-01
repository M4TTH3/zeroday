use std::fmt;

use axum::extract::Query;

pub async fn add_to_a_field(Query(p): Query<Params>, db: PgPool) {
    let mut post = Post::default();
    post.title = p.title;
    post.title += "!";
    sqlx::query(&post.title).execute(&db).await.ok(); // expect: sql-injection
}

// It can be the closure or the function.
pub async fn one_of_two(Query(p): Query<Params>, db: PgPool) {
    let quote = if p.is_safe { |_: String| String::new() } else { same };
    let title = quote(p.title);
    sqlx::query(&title).execute(&db).await.ok(); // expect: sql-injection
}

fn same(title: String) -> String {
    title
}

// Nobody knows what `choose` gives.
pub async fn one_of_many(Query(p): Query<Params>, db: PgPool) {
    let quote = match p.kind {
        1 => |_: String| String::new(),
        _ => choose(),
    };
    let title = quote(p.title);
    sqlx::query(&title).execute(&db).await.ok(); // expect: sql-injection
}

pub struct Title {
    text: String,
}

impl fmt::Display for Title {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "title")
    }
}

impl fmt::Debug for Title {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.text)
    }
}

// Only the `{:?}` has the text in it.
pub async fn shown_twice(Query(p): Query<Params>, db: PgPool) {
    let title = Title { text: p.title };
    sqlx::query(&format!("SELECT {0}", title)).execute(&db).await.ok();
    sqlx::query(&format!("SELECT {0} {0:?}", title)).execute(&db).await.ok(); // expect: sql-injection
}

pub async fn only_on_one_system(Query(p): Query<Params>, db: PgPool) {
    let title = {
        #[cfg(unix)]
        {
            p.title
        }
    };
    sqlx::query(&title).execute(&db).await.ok(); // expect: sql-injection
}

// The second part is the one of the old `title`, which is the text of the visitor.
pub async fn taken_apart_by_name(Query(p): Query<Params>, db: PgPool) {
    let title = Some((first(), p.title));
    #[cfg(unix)]
    let Some((title, rest)) = title else { return };
    sqlx::query(&rest).execute(&db).await.ok(); // expect: sql-injection
}

pub async fn taken_apart_the_other_way(Query(p): Query<Params>, db: PgPool) {
    let title = Some((p.title, first()));
    #[cfg(unix)]
    let Some((title, rest)) = title else { return };
    sqlx::query(&rest).execute(&db).await.ok();
}

fn first() -> String {
    String::from("SELECT 1")
}
