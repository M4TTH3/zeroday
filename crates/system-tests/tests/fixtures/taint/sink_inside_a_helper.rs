use axum::extract::Path;

pub async fn delete(
    Path(name): Path<String>, // route: sql-injection
    db: Db,
) {
    let q = format!("DELETE FROM files WHERE name = '{name}'"); // route: sql-injection
    db.run(&q).await; // route: sql-injection
}

impl Db {
    async fn run(
        &self,
        command: &str, // route: sql-injection
    ) {
        sqlx::query(command).execute(&self.pool).await; // expect: sql-injection
    }
}
