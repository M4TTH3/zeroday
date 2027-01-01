use axum::extract::Query;

/// The number of rows has nothing of the text in it, but the text still gets into the SQL.
fn insert(name: &str) -> usize {
    sqlx::query(&format!("insert '{name}'")); // expect: sql-injection, sql-injection
    1
}

async fn save(Query(name): Query<String>) {
    let rows = insert(&name);
    sqlx::query(&rows);
}

async fn save_each(Query(names): Query<Vec<String>>) {
    names.iter().map(|name| insert(name)).sum();
}

async fn render(Query(name): Query<String>) {
    let mut sql = String::new();
    billing::render(&name, &mut sql);
    sqlx::query(&sql); // expect: sql-injection
}

async fn render_size(Query(name): Query<String>) {
    let size = billing::render(&name, 1);
    sqlx::query(&size);
}

async fn text_of_macro(Query(name): Query<String>) {
    sqlx::query(&billing::sql!("select '{name}'")); // expect: sql-injection
}

async fn other_part_of_macro(Query(name): Query<String>) {
    sqlx::query(&billing::sql!("select 1", name));
}

async fn rows(Query(name): Query<String>) {
    let rows = billing::query("select 1", &name);
    sqlx::query(&rows); // expect: sql-injection
}
