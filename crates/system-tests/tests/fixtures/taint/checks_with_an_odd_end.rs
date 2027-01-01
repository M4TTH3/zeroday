use anyhow::{Result, anyhow, bail};
use axum::extract::Query;

const COLUMNS: [&str; 2] = ["id", "title"];

macro_rules! yes {
    () => {
        return true
    };
}

// Each of these only goes on with a name from the list.
pub async fn list(Query(p): Query<Params>, db: PgPool) -> Result<()> {
    with_bail(&p.one)?;
    sqlx::query(&format!("SELECT {} FROM posts", p.one)).execute(&db).await?;
    with_a_question_mark(&p.two)?;
    sqlx::query(&format!("SELECT {} FROM posts", p.two)).execute(&db).await?;
    if with_a_panic(&p.three) {
        sqlx::query(&format!("SELECT {} FROM posts", p.three)).execute(&db).await?;
    }
    let Some(_) = with_nothing(&p.four) else {
        bail!("no such column");
    };
    sqlx::query(&format!("SELECT {} FROM posts", p.four)).execute(&db).await?;
    if with_a_closure(&p.five) {
        sqlx::query(&format!("SELECT {} FROM posts", p.five)).execute(&db).await?;
    }
    if in_this_build(&p.six) {
        sqlx::query(&format!("SELECT {} FROM posts", p.six)).execute(&db).await?;
    }
    Ok(())
}

fn with_bail(name: &str) -> Result<()> {
    if COLUMNS.contains(&name) {
        return Ok(());
    }
    bail!("no column {name}")
}

fn with_a_question_mark(name: &str) -> Result<()> {
    if COLUMNS.contains(&name) { Ok(()) } else { Err(anyhow!("no such column"))? }
}

fn with_a_panic(name: &str) -> bool {
    if COLUMNS.contains(&name) {
        return true;
    }
    panic!("no such column")
}

fn with_nothing(name: &str) -> Option<()> {
    if COLUMNS.contains(&name) { Some(()) } else { None }
}

fn in_this_build(name: &str) -> bool {
    return {
        #[cfg(unix)]
        {
            COLUMNS.contains(&name)
        }
    };
}

// The `return` in the macro only leaves the closure.
fn with_a_closure(name: &str) -> bool {
    let is_open = || {
        yes!();
    };
    log::info!("open: {}", is_open());
    COLUMNS.contains(&name)
}

// Another error than `Gone` goes on.
pub async fn show(Query(p): Query<Params>, db: PgPool) -> Result<()> {
    if let Err(error @ ColumnError::Gone) = check(&p.one) {
        bail!(error);
    }
    sqlx::query(&format!("SELECT {} FROM posts", p.one)).execute(&db).await?; // expect: sql-injection
    Ok(())
}

fn check(name: &str) -> Result<(), ColumnError> {
    if COLUMNS.contains(&name) { Ok(()) } else { Err(ColumnError::Unknown) }
}

// The name is another one after the check.
pub async fn rename(Query(p): Query<Params>, db: PgPool) -> Result<()> {
    let mut post = Post::default();
    sort(&mut post, p.one, &db).await
}

async fn sort(post: &mut Post, name: String, db: &PgPool) -> Result<()> {
    let is_known = COLUMNS.contains(&post.column);
    set_column(post, name);
    if is_known {
        sqlx::query(&format!("SELECT {} FROM posts", post.column)).execute(db).await?; // expect: sql-injection
    }
    Ok(())
}

fn set_column(post: &mut Post, name: String) {
    post.column = name;
}
