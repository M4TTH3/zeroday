//! Another file, so that one of them can change.

pub struct Far;

impl Far {
    pub fn put(&self, text: &str) {
        sqlx::query(text); // expect: sql-injection untriaged
    }
}
