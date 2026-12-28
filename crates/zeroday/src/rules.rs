//! The rules that come with zeroday.

use zeroday_sdk::{Code, FileCx, Findings, Kind, Plugin};

/// Reports every `x.unwrap()`, and every `Option::unwrap`.
pub struct Unwrap;

impl Plugin for Unwrap {
    fn id(&self) -> &'static str {
        "unwrap"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        let is_function = |code: Code| match code.kind() {
            Kind::Path { segments, .. } => segments.len() > 1 && code.name() == "unwrap",
            _ => false,
        };
        let mut found = cx.method_calls("unwrap");
        found.extend(cx.find(is_function));
        for code in found {
            out.report(code, "unwrap panics if the value is None or Err");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn finds_unwrap() {
        check(Unwrap)
            .file(
                "src/lib.rs",
                "fn f() { x.unwrap(); x.r#unwrap(); x.unwrap::<T>(); }",
            )
            .finds(3);
        check(Unwrap)
            .file(
                "src/lib.rs",
                "fn f() { Option::unwrap(x); x.map(Result::unwrap); }",
            )
            .finds(2);
    }

    #[test]
    fn leaves_other_names_alone() {
        check(Unwrap)
            .file(
                "src/lib.rs",
                "fn unwrap() {} fn f() { unwrap(); x.unwrap_or(1); }",
            )
            .finds(0);
    }
}
