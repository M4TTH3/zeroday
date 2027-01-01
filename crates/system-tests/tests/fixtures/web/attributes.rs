//! Attributes that give the inputs of a function to everybody.

use async_graphql::{ComplexObject, Context, Object, Subscription};
use juniper::{graphql_object, graphql_subscription};

pub struct Query;

#[Object]
impl Query {
    async fn by_object(&self, _: &Context<'_>, name: String) {
        sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
    }

    #[graphql(skip)]
    async fn inner(&self, name: String) {
        sqlx::query(&format!("SELECT {name}")).execute(&db()).await;
    }
}

#[ComplexObject]
impl Query {
    async fn by_complex_object(&self, _: &Context<'_>, name: String) {
        sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
    }
}

#[Subscription]
impl Query {
    async fn by_subscription(&self, _: &Context<'_>, name: String) {
        sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
    }
}

#[graphql_object]
impl Query {
    async fn by_graphql_object(&self, _: &Context<'_>, name: String) {
        sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
    }
}

#[graphql_subscription]
impl Query {
    async fn by_graphql_subscription(&self, _: &Context<'_>, name: String) {
        sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
    }
}

// A function of leptos that only runs on the server.
#[server]
pub async fn add(name: String) {
    sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
}

// Nobody gives these to a router here.
#[endpoint]
async fn by_endpoint(name: String) {
    sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
}

#[handler]
async fn by_handler(name: String) {
    sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
}

#[routes]
async fn by_routes(name: String) {
    sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
}

// A program of spin.
#[http_component]
async fn answer(name: String) {
    sqlx::query(&format!("SELECT {name}")).execute(&db()).await; // expect: sql-injection
}
