//! `index.scip` knows the types here, and zeroday alone does not, because a macro
//! hides them. After a change, run `rust-analyzer scip . --output index.scip`.

mod far;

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

    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        let text = std::str::from_utf8(bytes).map_err(std::io::Error::other)?;
        sqlx::query(text); // expect: sql-injection untriaged
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn write(Query(p): Query<Params>, to: &mut dyn Write) {
    let to = make!(to);
    to.write(p.name.as_bytes());
}

// An index only sees the code for one computer, and that is not enough to be sure. So
// each of these is reported with it too.

pub struct Os;

#[cfg(unix)]
impl Os {
    pub fn run_on(&self, text: &str) {
        println!("{text}");
    }
}

#[cfg(windows)]
impl Os {
    pub fn run_on(&self, text: &str) {
        sqlx::query(text); // expect: sql-injection untriaged
    }
}

pub fn on_any_system(Query(p): Query<Params>) {
    let os = make!(Os);
    os.run_on(&p.name);
}

// A type without a name can have a trait too.
pub trait Look {
    fn look_up(&self, text: &str);
}

impl Look for [u8; 4] {
    fn look_up(&self, text: &str) {
        sqlx::query(text); // expect: sql-injection untriaged
    }
}

impl Look for u32 {
    fn look_up(&self, _text: &str) {}
}

pub fn look(Query(p): Query<Params>, look: &dyn Look) {
    let look = make!(look);
    look.look_up(&p.name);
}

// `Box<W>` has its own `write_all`, and that calls yours.
pub fn boxed(Query(p): Query<Params>, to: Box<dyn Write>) {
    let mut to = make!(to);
    to.write_all(p.name.as_bytes());
}

// A macro can use its input for several types.
pub enum Any {
    Mail(Letter),
    Db(Row),
}

pub struct Letter;

impl Letter {
    pub fn keep(&self, _text: &str) {}
}

pub struct Row;

impl Row {
    pub fn keep(&self, text: &str) {
        sqlx::query(text); // expect: sql-injection untriaged
    }
}

macro_rules! dispatch {
    ($any:expr, $x:ident, $run:expr) => {
        match $any {
            Any::Mail($x) => $run,
            Any::Db($x) => $run,
        }
    };
}

pub fn keep(Query(p): Query<Params>, any: Any) {
    dispatch!(any, x, x.keep(&p.name));
}

// The type of a value can also be another one there.
pub struct Table;

impl Table {
    pub fn rename(&self, text: &str) {
        sqlx::query(text); // expect: sql-injection untriaged
    }
}

pub struct Folder;

impl Folder {
    pub fn rename(&self, _text: &str) {}
}

#[cfg(windows)]
fn open() -> Table {
    Table
}

#[cfg(not(windows))]
fn open() -> Folder {
    Folder
}

pub fn rename(Query(p): Query<Params>) {
    let opened = make!(open());
    opened.rename(&p.name);
}

// This is in another file.
pub fn put(Query(p): Query<Params>) {
    let far = make!(far::Far);
    far.put(&p.name);
}
