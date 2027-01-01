use axum::extract::Query;

fn run_raw(text: &str) {
    sqlx::raw_sql(text); // expect: sql-injection
}

async fn sql_for_sql(Query(text): Query<String>) {
    sqlx::query(&clean::sql(&text));
}

async fn sql_for_path(Query(text): Query<String>) {
    std::fs::read(&clean::sql(&text)); // expect: path-traversal
}

async fn sql_for_program(Query(text): Query<String>) {
    std::process::Command::new("sh").arg("-c").arg(&clean::sql(&text)); // expect: command-injection
}

async fn sql_for_address(Query(text): Query<String>) {
    reqwest::get(&clean::sql(&text)); // expect: request-forgery
}

async fn path_for_sql(Query(text): Query<String>) {
    sqlx::query(&clean::path(&text)); // expect: sql-injection
}

async fn path_for_path(Query(text): Query<String>) {
    std::fs::read(&clean::path(&text));
}

async fn path_for_program(Query(text): Query<String>) {
    std::process::Command::new("sh").arg("-c").arg(&clean::path(&text)); // expect: command-injection
}

async fn path_for_address(Query(text): Query<String>) {
    reqwest::get(&clean::path(&text)); // expect: request-forgery
}

async fn program_for_sql(Query(text): Query<String>) {
    sqlx::query(&clean::program(&text)); // expect: sql-injection
}

async fn program_for_path(Query(text): Query<String>) {
    std::fs::read(&clean::program(&text)); // expect: path-traversal
}

async fn program_for_program(Query(text): Query<String>) {
    std::process::Command::new("sh").arg("-c").arg(&clean::program(&text));
}

async fn program_for_address(Query(text): Query<String>) {
    reqwest::get(&clean::program(&text)); // expect: request-forgery
}

async fn address_for_sql(Query(text): Query<String>) {
    sqlx::query(&clean::address(&text)); // expect: sql-injection
}

async fn address_for_path(Query(text): Query<String>) {
    std::fs::read(&clean::address(&text)); // expect: path-traversal
}

async fn address_for_program(Query(text): Query<String>) {
    std::process::Command::new("sh").arg("-c").arg(&clean::address(&text)); // expect: command-injection
}

async fn address_for_address(Query(text): Query<String>) {
    reqwest::get(&clean::address(&text));
}

async fn raw(Query(text): Query<String>) {
    run_raw(&text); // expect: sql-injection
}

async fn clean_raw(Query(text): Query<String>) {
    run_raw(&clean::sql(&text));
}
