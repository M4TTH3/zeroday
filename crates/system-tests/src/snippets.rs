//! Rules with small examples of real bugs and safe code, to see how good the
//! real Jev is. They cost a little money, so they are only run by hand:
//!
//! ```bash
//! RULES=jev-unwrap,jev-sql,jev-secret,jev-shell,jev-path \
//!     cargo run -p system-tests -- check-questions
//! ```

use zeroday::sdk::{Code, Example, FileCx, Findings, Kind, Literal, Plugin};

pub struct Snippets {
    id: &'static str,
    question: &'static str,
    /// Whether a yes means that the code is safe.
    yes_is_safe: bool,
    /// Pieces of code, each after a line such as `//@ bug u7`.
    code: &'static str,
    find: for<'a> fn(&FileCx<'a>) -> Vec<Code<'a>>,
}

impl Snippets {
    pub fn all() -> [Self; 5] {
        [
            Snippets {
                id: "jev-unwrap",
                question: "Does `function` make sure that the value in `matched` is present \
                           before unwrapping it, so that this unwrap can never panic?",
                yes_is_safe: true,
                code: include_str!("../snippets/unwrap.rs"),
                find: |cx| cx.method_calls("unwrap"),
            },
            Snippets {
                id: "jev-sql",
                question: "Can text chosen by the user of the program end up inside the SQL \
                           string in `matched`?",
                yes_is_safe: false,
                code: include_str!("../snippets/sql.rs"),
                find: |cx| cx.calls("sqlx::query"),
            },
            Snippets {
                id: "jev-secret",
                question: "Is the string in `matched` a password, key or token that would let \
                           someone log in to a system?",
                yes_is_safe: false,
                code: include_str!("../snippets/secret.rs"),
                find: named_texts,
            },
            Snippets {
                id: "jev-shell",
                question: "Can text chosen by the user of the program become part of a shell \
                           command line in `matched`?",
                yes_is_safe: false,
                code: include_str!("../snippets/shell.rs"),
                find: |cx| {
                    let runs = cx.method_calls("output").into_iter();
                    runs.filter_map(Code::receiver).collect()
                },
            },
            Snippets {
                id: "jev-path",
                question: "Does `function` make sure that the file in `matched` cannot be outside \
                           the intended folder, for example by rejecting `..`?",
                yes_is_safe: true,
                code: include_str!("../snippets/path.rs"),
                find: |cx| cx.calls("File::open"),
            },
        ]
    }
}

/// Every constant or variable that is set to a text.
fn named_texts<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    cx.find(|code| match code.kind() {
        Kind::Global { value, .. } | Kind::Let { value, .. } => {
            value.is_some_and(|value| matches!(code.at(value).kind(), Kind::Literal(Literal::Text)))
        }
        _ => false,
    })
}

impl Plugin for Snippets {
    fn id(&self) -> &'static str {
        self.id
    }

    /// A real key in a test is leaked too.
    fn include_tests(&self) -> bool {
        self.id == "jev-secret"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for code in (self.find)(cx) {
            let finding = out.report(code, "is this a bug?");
            match self.yes_is_safe {
                true => finding.dismiss_if_yes("safe", self.question),
                false => finding.dismiss_if_no("unsafe", self.question),
            };
        }
    }

    fn examples(&self) -> Vec<Example> {
        let question = if self.yes_is_safe { "safe" } else { "unsafe" };
        let pieces = self.code.split("//@ ").skip(1);
        pieces
            .map(|piece| {
                let (about, code) = piece.split_once('\n').expect("a line about it");
                match about.starts_with("bug") {
                    true => Example::bug(question, code),
                    false => Example::safe(question, code),
                }
            })
            .collect()
    }
}
