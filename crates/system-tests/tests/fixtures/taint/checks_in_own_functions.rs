use axum::extract::Query;

const COLUMNS: [&str; 2] = ["id", "title"];

pub async fn list(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if !is_column(&p.sort) {
        return Err(Error::BadColumn);
    }
    sqlx::query(&format!("SELECT * FROM posts ORDER BY {}", p.sort)).execute(&db).await?;
    check_table(&p.table)?;
    sqlx::query(&format!("SELECT * FROM {}", p.table)).execute(&db).await?;
    check_length(&p.name)?;
    sqlx::query(&format!("SELECT {} FROM posts", p.name)).execute(&db).await?; // expect: sql-injection
    Ok(())
}

fn is_column(name: &str) -> bool {
    !name.is_empty() && COLUMNS.contains(&name)
}

fn check_table(name: &str) -> Result<(), Error> {
    match name {
        "posts" | "drafts" => Ok(()),
        _ => Err(Error::BadTable),
    }
}

// It only looks at the list if the name is long.
fn check_length(name: &str) -> Result<(), Error> {
    if name.len() < 9 {
        return Ok(());
    }
    if COLUMNS.contains(&name) { Ok(()) } else { Err(Error::BadColumn) }
}

// The answer can wait in a variable, unless it is about something else by then.
pub async fn list_later(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    let is_known = is_column(&p.sort);
    log::info!("sorting");
    if !is_known {
        return Err(Error::BadColumn);
    }
    sqlx::query(&format!("SELECT * FROM posts ORDER BY {}", p.sort)).execute(&db).await?;
    let mut name = "id".to_owned();
    let is_known = is_column(&name);
    name = p.name;
    if !is_known {
        return Err(Error::BadColumn);
    }
    sqlx::query(&format!("SELECT {name} FROM posts")).execute(&db).await?; // expect: sql-injection
    Ok(())
}

// Only the function has the new name, and the old one goes into the command.
pub async fn sort(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if !is_direction(&p.sort) {
        return Err(Error::BadColumn);
    }
    sqlx::query(&format!("SELECT * FROM posts ORDER BY {}", p.sort)).execute(&db).await?; // expect: sql-injection
    Ok(())
}

fn is_direction(mut name: &str) -> bool {
    name = name.rsplit(' ').next().unwrap_or_default();
    name == "asc" || name == "desc"
}

// It also says that nothing is wrong if there is no dot.
pub async fn show(Query(p): Query<Params>, db: PgPool) -> Result<(), Error> {
    if problem(&p.name).is_some() {
        return Err(Error::BadColumn);
    }
    sqlx::query(&format!("SELECT {} FROM posts", p.name)).execute(&db).await?; // expect: sql-injection
    Ok(())
}

fn problem(name: &str) -> Option<Error> {
    name.find('.')?;
    if COLUMNS.contains(&name) { None } else { Some(Error::BadColumn) }
}
