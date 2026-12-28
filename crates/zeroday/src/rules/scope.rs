use zeroday_sdk::{Example, FileCx, Findings, Limits, Plugin, ProjectCx, Scope, Trust};

/// Says which files a rule is about.
///
/// ```
/// use zeroday::check;
/// use zeroday::rules::{InFiles, Unwrap};
///
/// check(Unwrap.except_in("src/generated"))
///     .file("src/main.rs", "fn main() { x.unwrap(); }")
///     .file("src/generated/api.rs", "fn f() { x.unwrap(); }")
///     .finds(1);
/// ```
///
/// The other files are still read, so a rule can follow data through them. It only
/// reports nothing there.
///
/// [`Decision`](super::Decision) has the same settings already, and
/// [`leave_out`] is for all rules at once.
pub trait InFiles: Plugin + Sized {
    /// Only reports something in these files. Works like
    /// [`Decision::in_files`](super::Decision::in_files), and can be used several
    /// times too.
    ///
    /// # Panics
    ///
    /// If there is a mistake in the pattern, or if it is a list with commas.
    #[track_caller]
    fn in_files(self, files: &'static str) -> Within<Self> {
        Within::new(self).in_files(files)
    }

    /// Reports nothing in these files. Works like
    /// [`Decision::except_in`](super::Decision::except_in).
    ///
    /// # Panics
    ///
    /// Like [`InFiles::in_files`], or if no file is left.
    #[track_caller]
    fn except_in(self, files: &'static str) -> Within<Self> {
        Within::new(self).except_in(files)
    }
}

impl<P: Plugin> InFiles for P {}

/// Leaves out files for all rules, such as code that a program wrote.
///
/// ```no_run
/// use zeroday::plugins;
/// use zeroday::rules::{SqlInjection, Unwrap, leave_out};
///
/// fn main() -> std::process::ExitCode {
///     zeroday::run(leave_out("src/generated", plugins![SqlInjection, Unwrap]))
/// }
/// ```
///
/// `files` works like in [`InFiles::except_in`].
///
/// # Panics
///
/// Like [`InFiles::except_in`].
#[track_caller]
pub fn leave_out(files: &'static str, rules: Vec<Box<dyn Plugin>>) -> Vec<Box<dyn Plugin>> {
    let mut left = Vec::new();
    for rule in rules {
        left.push(Box::new(rule.except_in(files)) as Box<dyn Plugin>);
    }
    left
}

/// A rule that is only about some files. Comes from [`InFiles`].
#[must_use]
pub struct Within<P> {
    rule: P,
    scope: Scope,
}

impl<P> Within<P> {
    fn new(rule: P) -> Self {
        Within {
            rule,
            scope: Scope::default(),
        }
    }

    /// See [`InFiles::in_files`].
    ///
    /// # Panics
    ///
    /// Like [`InFiles::in_files`].
    #[track_caller]
    pub fn in_files(mut self, files: &'static str) -> Self {
        self.scope.add_only(files);
        self
    }

    /// See [`InFiles::except_in`].
    ///
    /// # Panics
    ///
    /// Like [`InFiles::except_in`].
    #[track_caller]
    pub fn except_in(mut self, files: &'static str) -> Self {
        self.scope.add_except(files);
        self
    }
}

impl<P: Plugin> Plugin for Within<P> {
    fn id(&self) -> &'static str {
        self.rule.id()
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        self.rule.check_file(cx, out);
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        self.rule.check_project(cx, out);
        self.scope.note_unused(cx, self.include_tests());
    }

    fn covers(&self, path: &str) -> bool {
        self.scope.has(path) && self.rule.covers(path)
    }

    fn include_tests(&self) -> bool {
        self.rule.include_tests()
    }

    fn why(&self) -> Option<&'static str> {
        self.rule.why()
    }

    fn limits(&self) -> Limits {
        self.rule.limits()
    }

    fn trust(&self) -> Trust {
        self.rule.trust()
    }

    fn examples(&self) -> Vec<Example> {
        self.rule.examples()
    }
}
