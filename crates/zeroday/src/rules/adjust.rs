use zeroday_sdk::{Example, FileCx, Findings, Limits, Plugin, ProjectCx, Scope, Taint, Trust};

/// Changes a rule for your project, without a new one.
///
/// ```
/// use zeroday::check;
/// use zeroday::rules::{Adjust, Unwrap};
///
/// check(Unwrap.except_in("src/generated"))
///     .file("src/main.rs", "fn main() { x.unwrap(); }")
///     .file("src/generated/api.rs", "fn f() { x.unwrap(); }")
///     .finds(1);
/// ```
///
/// The other files are still read, so a rule can follow data through them. It only
/// reports nothing there. [`Decision`](super::Decision) has these two settings
/// already. For all rules at once, there are [`leave_out`] and [`with_limits`].
///
/// You can also tell a rule more about your own code:
///
/// ```
/// use zeroday::check;
/// use zeroday::rules::{Adjust, ArchivePath};
/// use zeroday::sdk::call;
///
/// let rule = ArchivePath.with_taint(|_, taint| {
///     taint.cleaned_by(call("crate::safe_join"))
/// });
/// check(rule)
///     .file(
///         "src/lib.rs",
///         "fn unpack(entry: zip::read::ZipFile, out: &Path) {
///             std::fs::write(safe_join(out, entry.name()), b\"\");
///         }
///         fn safe_join(out: &Path, name: &str) -> PathBuf { out.join(name) }",
///     )
///     .finds(0);
/// ```
pub trait Adjust: Plugin + Sized {
    /// Only reports something in these files. Works like
    /// [`Decision::in_files`](super::Decision::in_files), and can be used several
    /// times too.
    ///
    /// # Panics
    ///
    /// If there is a mistake in the pattern, or if it is a list with commas.
    #[track_caller]
    fn in_files(self, files: &'static str) -> Adjusted<Self> {
        Adjusted::new(self).in_files(files)
    }

    /// Reports nothing in these files. Works like
    /// [`Decision::except_in`](super::Decision::except_in).
    ///
    /// # Panics
    ///
    /// Like [`Adjust::in_files`], or if no file is left.
    #[track_caller]
    fn except_in(self, files: &'static str) -> Adjusted<Self> {
        Adjusted::new(self).except_in(files)
    }

    /// Changes where the rule follows data from and to, and what makes it safe. Use it
    /// again for a second change.
    ///
    /// `change` gets the [`Taint`] of the rule and gives back the new one. With the
    /// [`ProjectCx`], it can also look for code by itself. Like in a rule of your own,
    /// the manifest lists what can hide a bug, and `scan --strict` ignores that.
    ///
    /// If the rule follows no data, the manifest says so.
    fn with_taint(
        self,
        change: impl Fn(&ProjectCx, Taint) -> Taint + Send + Sync + 'static,
    ) -> Adjusted<Self> {
        Adjusted::new(self).with_taint(change)
    }

    /// Changes what every issue of the rule says. Do it if data comes from somewhere else
    /// after [`Adjust::with_taint`], so that the old message is wrong. The IDs stay the
    /// same.
    ///
    /// ```
    /// use zeroday::rules::{Adjust, PathTraversal};
    /// use zeroday::sdk::input_of_type;
    ///
    /// let rule = PathTraversal
    ///     .with_taint(|_, taint| taint.source(input_of_type("crate::Settings")))
    ///     .with_message("the path of this file comes from a request or from the settings");
    /// ```
    fn with_message(self, message: &'static str) -> Adjusted<Self> {
        Adjusted::new(self).with_message(message)
    }

    /// Changes when an issue is dismissed, `open` or `unlikely`, and how much code the AI
    /// model sees. `change` gets the [`Limits`] of the rule and gives back the new ones.
    /// The manifest lists them.
    ///
    /// ```
    /// use zeroday::rules::{Adjust, SqlInjection};
    ///
    /// let rule = SqlInjection.with_limits(|limits| limits.max_steps(80).dismiss_at(0.9));
    /// ```
    fn with_limits(self, change: impl FnOnce(Limits) -> Limits) -> Adjusted<Self> {
        Adjusted::new(self).with_limits(change)
    }
}

impl<P: Plugin> Adjust for P {}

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
/// `files` works like in [`Adjust::except_in`].
///
/// # Panics
///
/// Like [`Adjust::except_in`].
#[track_caller]
pub fn leave_out(files: &'static str, rules: Vec<Box<dyn Plugin>>) -> Vec<Box<dyn Plugin>> {
    let mut left = Vec::new();
    for rule in rules {
        left.push(Box::new(rule.except_in(files)) as Box<dyn Plugin>);
    }
    left
}

/// Changes the limits of all rules, like [`Adjust::with_limits`]. This comes after what a rule
/// changed itself.
///
/// ```no_run
/// use zeroday::plugins;
/// use zeroday::rules::{PathTraversal, SqlInjection, with_limits};
///
/// fn main() -> std::process::ExitCode {
///     let rules = plugins![PathTraversal, SqlInjection];
///     zeroday::run(with_limits(|limits| limits.max_steps(80), rules))
/// }
/// ```
pub fn with_limits(
    change: impl Fn(Limits) -> Limits,
    rules: Vec<Box<dyn Plugin>>,
) -> Vec<Box<dyn Plugin>> {
    let mut limited = Vec::new();
    for rule in rules {
        limited.push(Box::new(rule.with_limits(&change)) as Box<dyn Plugin>);
    }
    limited
}

/// A rule with some changes. Comes from [`Adjust`].
#[must_use]
pub struct Adjusted<P> {
    rule: P,
    limits: Limits,
    scope: Scope,
    changes: Vec<Box<Change>>,
    message: Option<&'static str>,
}

type Change = dyn Fn(&ProjectCx, Taint) -> Taint + Send + Sync;

impl<P: Plugin> Adjusted<P> {
    fn new(rule: P) -> Self {
        Adjusted {
            limits: rule.limits(),
            rule,
            scope: Scope::default(),
            changes: Vec::new(),
            message: None,
        }
    }

    fn say(&self, out: &mut Findings) {
        if let Some(message) = self.message {
            out.say(message);
        }
    }

    /// See [`Adjust::in_files`].
    ///
    /// # Panics
    ///
    /// Like [`Adjust::in_files`].
    #[track_caller]
    pub fn in_files(mut self, files: &'static str) -> Self {
        self.scope.add_only(files);
        self
    }

    /// See [`Adjust::except_in`].
    ///
    /// # Panics
    ///
    /// Like [`Adjust::except_in`].
    #[track_caller]
    pub fn except_in(mut self, files: &'static str) -> Self {
        self.scope.add_except(files);
        self
    }

    /// See [`Adjust::with_taint`].
    pub fn with_taint(
        mut self,
        change: impl Fn(&ProjectCx, Taint) -> Taint + Send + Sync + 'static,
    ) -> Self {
        self.changes.push(Box::new(change));
        self
    }

    /// See [`Adjust::with_message`].
    pub fn with_message(mut self, message: &'static str) -> Self {
        self.message = Some(message);
        self
    }

    /// See [`Adjust::with_limits`].
    pub fn with_limits(mut self, change: impl FnOnce(Limits) -> Limits) -> Self {
        self.limits = change(self.limits);
        self
    }
}

impl<P: Plugin> Plugin for Adjusted<P> {
    fn id(&self) -> &'static str {
        self.rule.id()
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        self.say(out);
        self.rule.check_file(cx, out);
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        self.say(out);
        self.rule.check_project(cx, out);
        self.scope.note_unused(cx, self.include_tests());
        if !self.changes.is_empty() {
            cx.note_unused_taint();
        }
    }

    fn covers(&self, path: &str) -> bool {
        self.scope.has(path) && self.rule.covers(path)
    }

    fn adjust_taint(&self, cx: &ProjectCx, taint: Taint) -> Taint {
        let taint = self.rule.adjust_taint(cx, taint);
        let changes = self.changes.iter();
        changes.fold(taint, |taint, change| change(cx, taint))
    }

    fn include_tests(&self) -> bool {
        self.rule.include_tests()
    }

    fn why(&self) -> Option<&'static str> {
        self.rule.why()
    }

    fn limits(&self) -> Limits {
        self.limits
    }

    fn trust(&self) -> Trust {
        self.rule.trust()
    }

    fn examples(&self) -> Vec<Example> {
        self.rule.examples()
    }
}
