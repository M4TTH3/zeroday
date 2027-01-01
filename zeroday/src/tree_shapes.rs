use zeroday::sdk::{Code, Findings, Kind, Plugin, ProjectCx, Scope};

use crate::exceptions::report_others;

/// The engine gets calls and jumps as core steps, so that it works for every language. This finds
/// where it looks for the code of one in the tree, as in `Kind::Call { .. }`.
///
/// For a question about a single piece of code, [`Tree`](zeroday_ast::Tree) has `call`, `behind`,
/// `creation` and `input`. They are the same for every language too.
pub struct NoTreeShapes {
    scope: Scope,
}

/// What core steps and these questions are there for.
const SHAPES: &[&str] = &[
    // Calls, and what takes a value from another one.
    "Await",
    "Borrow",
    "Call",
    "Cast",
    "Macro",
    "MethodCall",
    "OrReturn",
    // Variables and inputs.
    "Let",
    "LetCondition",
    "Param",
    // Jumps.
    "Arm",
    "Break",
    "Continue",
    "For",
    "If",
    "Loop",
    "Match",
    "Return",
    "While",
];

/// Where the engine still names one.
const STILL_THERE: &[&str] = &[
    // They go from a value to the pattern that takes it apart.
    "shown.rs::read_from_self",
    "shown.rs::read_by",
    "letters.rs::call_says",
    // What is written at a `let`, such as its type, or around a pattern.
    "body.rs::is_another_type",
    "body.rs::statement_of",
    "links.rs::share",
    // A `break` in a loop, and the end of a function next to a `return`.
    "body.rs::gets",
    "next.rs::leave",
    // So that the order of the blocks stays the same.
    "body.rs::done",
    "body.rs::is_no_value",
    "body.rs::is_on_the_way",
];

impl NoTreeShapes {
    /// For the files in a folder.
    pub fn in_files(folder: &'static str) -> Self {
        let mut scope = Scope::default();
        scope.add_only(folder);
        NoTreeShapes { scope }
    }
}

impl Plugin for NoTreeShapes {
    fn id(&self) -> &'static str {
        "engine-reads-the-steps"
    }

    fn covers(&self, path: &str) -> bool {
        self.scope.has(path)
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let message =
            "take this from the core steps, or ask `Tree::call`, `behind`, `creation` or `input`";
        report_others(cx, out, STILL_THERE, is_a_shape, message);
        self.scope.note_unused(cx, false);
    }
}

/// Whether some code is a name such as `Kind::Call`.
fn is_a_shape(code: Code) -> bool {
    let is_name = matches!(code.kind(), Kind::Path { .. } | Kind::NamedType { .. });
    is_name
        && code.full_names().iter().any(|name| {
            let mut words = name.rsplit("::");
            let shape = words.next().unwrap_or_default();
            let is_kind = words.next() == Some("Kind") && words.last() == Some("zeroday_ast");
            is_kind && SHAPES.contains(&shape)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroday::check;

    fn rule() -> NoTreeShapes {
        NoTreeShapes::in_files("src")
    }

    #[test]
    fn finds_shapes_and_no_steps() {
        let code = r#"
            use zeroday_ast::{Kind, NodeId, Tree, steps::StepKind};
            fn args(tree: &Tree, node: NodeId) -> usize {
                match tree.kind(node) {
                    Kind::Call { args, .. } | Kind::MethodCall { args, .. } => args.len(),
                    Kind::Literal(_) => 0,
                    _ => 1,
                }
            }
            fn is_call(step: &StepKind) -> bool { matches!(step, StepKind::Call { .. }) }
            fn is_last(tree: &Tree, node: NodeId) -> bool {
                matches!(tree.kind(node), zeroday_ast::Kind::Return { .. })
            }"#;
        check(rule()).file("src/a.rs", code).finds(3);
        check(rule()).file("other/a.rs", code).finds(0);
    }

    #[test]
    fn an_exception_is_only_for_its_own_place() {
        let code = r#"
            use zeroday_ast::{Kind, NodeId, Tree};
            fn done(tree: &Tree, node: NodeId) -> bool {
                matches!(tree.kind(node), Kind::Let { .. })
            }"#;
        check(rule()).file("src/build/body.rs", code).finds(0);
        check(rule()).file("src/site.rs", code).finds(1);
    }
}
