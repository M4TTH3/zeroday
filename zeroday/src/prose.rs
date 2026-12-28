use zeroday::sdk::{FileCx, Findings, Plugin};

/// Comments are for people, and short sentences are easier to read.
pub struct NoSemicolons;

impl Plugin for NoSemicolons {
    fn id(&self) -> &'static str {
        "no-semicolons-in-comments"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        let mut is_code = false;
        let mut last_line = 0;
        for comment in cx.comments() {
            // An example ends with its comment, even if nobody closed it.
            is_code &= comment.line() == last_line + 1;
            last_line = comment.line();
            if comment.text().contains("```") {
                is_code = !is_code;
            } else if !is_code && has_semicolon(comment.text()) {
                out.report(comment, "write two sentences");
            }
        }
    }
}

/// Whether there is one outside of `code`.
fn has_semicolon(comment: &str) -> bool {
    comment.split('`').step_by(2).any(|text| text.contains(';'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroday::check;

    #[test]
    fn code_may_have_semicolons() {
        let code = "
            // One; two.
            /// `let x = 1;` is fine.
            /// ```
            /// let y = 2;
            /// ```
            fn f() { g(); } // three;
            /// ```
            fn g() {}
            // four;";
        check(NoSemicolons).file("src/lib.rs", code).finds(3);
    }
}
