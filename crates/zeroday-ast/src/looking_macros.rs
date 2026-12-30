//! Macros of libraries that only look at what they get.

/// Whether nothing gets into the inputs of `error!` or another macro with this name. What it
/// gives can have all of them in it, as with `format!`.
pub fn only_looks(name: &str) -> bool {
    matches!(
        name,
        "anyhow"
            | "assert"
            | "assert_eq"
            | "assert_ne"
            | "bail"
            | "concat"
            | "dbg"
            | "debug"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "ensure"
            | "eprint"
            | "eprintln"
            | "error"
            | "event"
            | "format"
            | "format_args"
            | "info"
            | "json"
            | "log"
            | "matches"
            | "panic"
            | "print"
            | "println"
            | "query"
            | "query_as"
            | "query_scalar"
            | "span"
            | "todo"
            | "trace"
            | "unreachable"
            | "vec"
            | "warn"
    )
}
