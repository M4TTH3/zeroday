use zeroday::sdk::{FileCx, Findings, Plugin};

/// Only `src/main.rs` may stop the program.
pub struct NoExit;

impl Plugin for NoExit {
    fn id(&self) -> &'static str {
        "no-exit"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        if cx.path() == "src/main.rs" {
            return;
        }
        for call in cx.calls("std::process::exit") {
            out.report(call, "return an error instead, so main can clean up");
        }
    }
}

#[cfg(test)]
mod tests {
    use zeroday::check;

    use super::*;

    #[test]
    fn finds_exit() {
        check(NoExit)
            .file("src/lib.rs", "use std::process; fn f() { process::exit(1); }")
            .finds(1);
    }

    #[test]
    fn main_may_exit() {
        check(NoExit)
            .file("src/main.rs", "fn main() { std::process::exit(1); }")
            .finds(0);
    }
}
