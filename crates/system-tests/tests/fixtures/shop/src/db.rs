use axum::http::StatusCode;
use sqlx::PgPool;

use crate::auth::User;

const ORDERS: &str = "orders";

pub struct Order {
    pub id: i64,
    pub customer: i64,
}

pub struct Shop {
    pool: PgPool,
}

pub async fn session(name: &axum::http::HeaderValue) -> Option<User> {
    let id = name.to_str().ok()?.parse().ok()?;
    Some(User { id, is_admin: false })
}

impl Shop {
    pub fn open() -> anyhow::Result<Self> {
        Ok(Shop { pool: PgPool::connect_lazy("postgres://localhost/shop")? })
    }

    pub async fn order(&self, id: i64) -> sqlx::Result<Order> {
        let (id, customer) = sqlx::query_as("SELECT id, customer FROM orders WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await?;
        Ok(Order { id, customer })
    }

    pub async fn delete_order(&self, id: i64) -> sqlx::Result<()> {
        let sql = format!("DELETE FROM {ORDERS} WHERE id = $1");
        sqlx::query(&sql).bind(id).execute(&self.pool).await?;
        Ok(())
    }

    /// Before a test of the shop.
    pub async fn clear(&self, old_only: bool) -> sqlx::Result<()> {
        let mut sql = String::from("DELETE FROM ");
        sql.push_str(ORDERS);
        if old_only {
            sql.push_str(" WHERE created < now() - interval '1 year'");
        }
        sqlx::query(&sql).execute(&self.pool).await?; // expect: delete-needs-where
        Ok(())
    }

    pub async fn move_order(&self, id: i64, to: i64) -> anyhow::Result<bool> {
        let tx = self.pool.begin().await?; // expect: transaction-needs-an-end
        let count = change_customer(&tx, id, to).await?;
        if count == 0 {
            return Ok(false);
        }
        if count > 1 {
            note_change(&tx, id).await?;
        }
        tx.commit().await?; // expect: commit-needs-a-note
        Ok(true)
    }

    /// Gives an order to somebody else, and answers with how that went.
    pub async fn give_away(&self, id: i64, to: i64) -> StatusCode {
        let Ok(tx) = self.pool.begin().await else { // expect: transaction-needs-an-end
            return StatusCode::SERVICE_UNAVAILABLE;
        };
        let Ok(1) = change_customer(&tx, id, to).await else {
            return StatusCode::NOT_FOUND;
        };
        if note_change(&tx, id).await.is_err() {
            return StatusCode::CONFLICT;
        }
        match tx.commit().await {
            Ok(()) => StatusCode::OK,
            Err(_) => StatusCode::CONFLICT,
        }
    }

    /// The same, but each way says how it ends.
    pub async fn take_back(&self, id: i64, to: i64) -> StatusCode {
        let Ok(tx) = self.pool.begin().await else {
            return StatusCode::SERVICE_UNAVAILABLE;
        };
        if !matches!(change_customer(&tx, id, to).await, Ok(1)) {
            let _ = tx.rollback().await;
            return StatusCode::NOT_FOUND;
        }
        if note_change(&tx, id).await.is_err() {
            let _ = tx.rollback().await;
            return StatusCode::CONFLICT;
        }
        match tx.commit().await {
            Ok(()) => StatusCode::OK,
            Err(_) => StatusCode::CONFLICT,
        }
    }

    pub async fn rename(&self, id: i64, name: &str) -> anyhow::Result<()> {
        let tx = self.pool.begin().await?;
        match set_name(&tx, id, name).await? {
            0 => tx.rollback().await?,
            _ => tx.commit().await?,
        }
        Ok(())
    }
}

async fn change_customer(_: &sqlx::Transaction<'_, sqlx::Postgres>, _: i64, _: i64) -> sqlx::Result<u64> {
    Ok(1)
}

async fn set_name(tx: &sqlx::Transaction<'_, sqlx::Postgres>, id: i64, _: &str) -> sqlx::Result<u64> {
    note_change(tx, id).await?;
    Ok(1)
}

async fn note_change(_: &sqlx::Transaction<'_, sqlx::Postgres>, _: i64) -> sqlx::Result<()> {
    Ok(())
}
