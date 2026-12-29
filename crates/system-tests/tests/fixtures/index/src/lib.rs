//! `index.scip` knows the types here, and zeroday alone does not, because a macro
//! hides them. After a change, run `rust-analyzer scip . --output index.scip`.

use std::io::Write;

use axum::extract::Query;

macro_rules! make {
    ($value:expr) => {
        $value
    };
}

pub struct Db;

impl Db {
    pub fn send(&self, text: &str) {
        sqlx::query(&format!("SELECT {text}")); // expect: sql-injection untriaged
    }
}

pub struct Mail(Vec<String>);

impl Mail {
    pub fn send(&mut self, text: &str) {
        self.0.push(text.to_owned());
    }
}

pub async fn load(Query(p): Query<Params>) {
    let db = make!(Db); // é
    std::future::ready(1).await;
    db.send(&p.name);
}

// Without the index, this counts as `Db::send`.
pub fn mail(Query(p): Query<Params>) {
    let mut mail = make!(Mail(Vec::new()));
    mail.send(&p.name);
}

// And so does this.
pub fn pass_on(Query(p): Query<Params>) {
    let (to, _from) = make!(std::sync::mpsc::channel::<String>());
    to.send(&p.name);
}

pub trait Store {
    fn find(&self, text: &str);
}

impl Store for Db {
    fn find(&self, text: &str) {
        sqlx::query(text); // expect: sql-injection untriaged
    }
}

impl Mail {
    pub fn find(&self, text: &str) {
        sqlx::query(text);
    }
}

pub fn search(Query(p): Query<Params>, store: &dyn Store) {
    let store = make!(store);
    store.find(&p.name);
}

// The trait is not from here, but the code for it is.
impl Write for Db {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let text = std::str::from_utf8(bytes).map_err(std::io::Error::other)?;
        sqlx::query(text); // expect: sql-injection untriaged
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn write(Query(p): Query<Params>, to: &mut dyn Write) {
    let to = make!(to);
    to.write(p.name.as_bytes());
}
