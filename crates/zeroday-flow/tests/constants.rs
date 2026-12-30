//! Checks data that goes through constants and `static`s.

mod support;

use support::look;
use zeroday_flow::{Taint, call};

fn count(code: &str) -> usize {
    let keys = Taint::new()
        .source(call("make_key"))
        .sink(call("send").arg(0));
    look(&keys, code).routes.len()
}

#[test]
fn what_is_in_a_constant_comes_out_of_it() {
    for code in [
        "const KEY: u8 = make_key(); fn f() { send(KEY); }",
        "static KEY: u8 = make_key(); fn f() { send(&KEY); }",
        "static KEY: LazyLock<S> = LazyLock::new(|| make_key()); fn f() { send(KEY.as_str()); }",
        "static KEY: LazyLock<S> = LazyLock::new(make_key); fn f() { send(&*KEY); }",
        "static KEY: Lazy<S> = Lazy::new(|| { let k = make_key(); k.trim().to_owned() }); fn f() { send(&KEY); }",
        "lazy_static! { static ref KEY: S = make_key(); } fn f() { send(&KEY); }",
        "thread_local! { static KEY: S = make_key(); } fn f() { KEY.with(|key| send(key)); }",
        // Through a function, or another constant.
        "fn load() -> S { make_key() } static KEY: S = load(); fn f() { send(&KEY); }",
        "const KEY: S = make_key(); fn key() -> S { KEY } fn f() { send(key()); }",
        "const A: S = make_key(); const B: S = A; fn f() { send(B); }",
        "const KEY: S = make_key(); fn f() { let key = KEY; let text = format!(\"a{key}\"); send(text); }",
        // One of a type, a trait, a module or a function.
        "struct A; impl A { const KEY: S = make_key(); fn f() { send(Self::KEY); } }",
        "struct A; impl A { const KEY: S = make_key(); } fn f() { send(A::KEY); }",
        "mod keys { pub const KEY: S = make_key(); } use keys::KEY; fn f() { send(KEY); }",
        "fn f() { const KEY: S = make_key(); send(KEY); }",
        // Only a part of it.
        "const ALL: [S; 2] = [make_key(), x()]; fn f() { send(ALL[0]); }",
        "const ALL: &[S] = &[make_key()]; fn f() { for key in ALL { send(key); } }",
        "const PAIR: (S, S) = (make_key(), x()); fn f() { send(PAIR.0); }",
        "const CONFIG: Config = Config { key: make_key(), id: x() }; fn f() { send(CONFIG.key); }",
        // The way ends in there.
        "static SENT: LazyLock<S> = LazyLock::new(|| send(make_key()));",
        "fn both() { send(make_key()) } static SENT: S = both();",
    ] {
        assert_eq!(count(code), 1, "{code}");
    }
}

#[test]
fn other_constants_are_only_fixed_values() {
    for code in [
        "const KEY: S = make_key(); const ID: S = x(); fn f() { send(ID); }",
        "const KEY: S = make_key(); fn f(key: S) { send(key); }",
        "const PAIR: (S, S) = (make_key(), x()); fn f() { send(PAIR.1); }",
        "const CONFIG: Config = Config { key: make_key(), id: x() }; fn f() { send(CONFIG.id); }",
        "const KEY: S = make_key(); fn f(key: S) { if key == KEY { send(1); } }",
        // They stand for each other, which Rust does not allow.
        "const A: S = B; const B: S = A; fn f() { send(A); }",
        "static ALL: &[F] = &[f]; fn f() { send(ALL); }",
    ] {
        assert_eq!(count(code), 0, "{code}");
    }
}
