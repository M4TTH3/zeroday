/// Code that shows whether a question works.
///
/// ```
/// use zeroday_sdk::Example;
///
/// let examples = [
///     Example::bug("guarded", "fn f() { m.get(&k).unwrap(); }"),
///     Example::safe("guarded", "fn f() { if m.contains_key(&k) { m.get(&k).unwrap(); } }")
///         .in_file("src/handlers/user.rs"),
/// ];
/// ```
#[derive(Clone, Debug)]
pub struct Example {
    /// The name of the question.
    pub question: &'static str,
    /// The code. The rule has to report it.
    pub code: &'static str,
    /// Whether it is a real bug, so the question must not dismiss it.
    pub is_bug: bool,
    /// The path of the file it is in.
    pub path: &'static str,
}

impl Example {
    /// A real bug. The question must not dismiss it.
    pub fn bug(question: &'static str, code: &'static str) -> Self {
        Example {
            question,
            code,
            is_bug: true,
            path: "src/lib.rs",
        }
    }

    /// Safe code. The question should dismiss it.
    pub fn safe(question: &'static str, code: &'static str) -> Self {
        Example {
            is_bug: false,
            ..Example::bug(question, code)
        }
    }

    /// Puts the code in another file than `src/lib.rs`, for rules that only
    /// look at some files.
    pub fn in_file(self, path: &'static str) -> Self {
        Example { path, ..self }
    }
}
