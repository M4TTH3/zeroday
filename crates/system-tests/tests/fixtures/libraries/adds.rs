mod by_its_name {
    use axum::extract::{Path, Query};
    use billing::Run;
    use std::sync::Arc;

    async fn of_a_macro(Query(name): Query<String>, db: billing::Pool) {
        // Nobody could say this without the trait.
        format!("select '{name}'").run_on(&db).await; // expect: sql-injection
    }

    async fn of_a_string(Query(name): Query<String>, db: billing::Pool) {
        name.run_on(&db).await; // expect: sql-injection
    }

    async fn of_a_str(Query(name): Query<Arc<String>>, db: billing::Pool) {
        name.trim().run_on(&db).await; // expect: sql-injection
    }

    async fn by_the_trait(Query(name): Query<String>, db: billing::Pool) {
        Run::run_on(&name, &db).await; // expect: sql-injection
    }

    async fn safe(Query(name): Query<String>, Path(id): Path<String>) {
        sqlx::query(&name.quoted());
        sqlx::query(id.trim().rows());
    }

    async fn of_another_library(Query(name): Query<other::Name>) {
        // This type can have a `quoted` itself.
        sqlx::query(&name.quoted()); // expect: sql-injection
    }

    mod without_it {
        use axum::extract::Query;

        async fn run(Query(name): Query<String>, db: billing::Pool) {
            name.run_on(&db).await;
        }

        async fn clean(Query(name): Query<String>) {
            sqlx::query(&name.quoted()); // expect: sql-injection
        }
    }
}

mod with_a_star {
    use axum::extract::Query;
    use billing::prelude::*;

    async fn run(Query(name): Query<String>, db: billing::Pool) {
        name.run_on(&db).await; // expect: sql-injection
    }

    async fn clean(Query(name): Query<String>) {
        sqlx::query(&name.quoted()); // expect: sql-injection
    }
}

mod in_one_function {
    use axum::extract::Query;

    async fn with(Query(name): Query<String>) {
        use billing::Run as _;
        sqlx::query(&name.quoted());
    }

    async fn without(Query(name): Query<String>) {
        sqlx::query(&name.quoted()); // expect: sql-injection
    }
}
