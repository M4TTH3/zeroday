mod db;

mod renamed {
    use sqlx::query as run;

    pub fn all() {
        run("SELECT 1"); // expect: raw-query
    }
}

mod in_a_group {
    use sqlx::{self, PgPool, query};

    pub fn all(pool: &PgPool) {
        query("SELECT 1"); // expect: raw-query
        sqlx::query("SELECT 2"); // expect: raw-query
    }
}

mod everything {
    use sqlx::*;

    pub fn all() {
        query("SELECT 1"); // expect: raw-query
    }
}

mod through_our_own_code {
    use crate::db;

    pub fn all() {
        db::query("SELECT 1"); // expect: raw-query
    }
}

mod something_else {
    fn query(_: &str) {}

    pub fn all() {
        query("SELECT 1");
        sqlx::query_as("SELECT 1");
    }
}
