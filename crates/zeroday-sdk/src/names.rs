//! Checks the names that a rule asks for. A name with a typo finds nothing, and that would look
//! like good news.

use zeroday_ast::{Kind, Place, Project};
use zeroday_flow::check_name;

use crate::{Code, ProjectCx, RuleRun};

impl RuleRun<'_> {
    /// Stops at a name that nothing in Rust can have, and lists one of the project's own under
    /// `problems` if it does not exist. `question` is where the rule wrote it.
    #[track_caller]
    pub(crate) fn check_name(&self, question: &'static str, name: &str) {
        check_name(name.strip_suffix('!').unwrap_or(name));
        self.check_own_name(question, name);
    }

    /// Only the second half of that, for questions about every piece of code.
    pub(crate) fn check_own_name(&self, question: &'static str, name: &str) {
        // `y/a/a::load` is from the second package called `a`.
        let is_own = name.starts_with("crate::") || name.contains('/');
        if !is_own || self.knows(name) {
            return;
        }
        if !has_name(self, name) {
            self.note_unknown(question, name);
        }
    }
}

impl ProjectCx<'_> {
    /// Whether the project defines something with this name, or uses it. That can be anything,
    /// such as a function, a macro, a module or a field. All questions already list a name under
    /// `problems` if it starts with `crate::` and does not exist, so you seldom need this.
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx};
    ///
    /// /// The rule is only for projects with a function for this.
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     if !cx.has_name("crate::auth::check") {
    ///         return;
    ///     }
    ///     // ...
    /// }
    /// ```
    pub fn has_name(self, name: &str) -> bool {
        has_name(self.run, name)
    }
}

fn has_name(run: &RuleRun, name: &str) -> bool {
    let project = run.sources.project();
    let name = name.strip_suffix('!').unwrap_or(name);
    // Most names are of something with a definition, and that is much faster.
    if project.has(name) || !project.macros(last(name)).is_empty() {
        return true;
    }
    project.files().any(|(id, file)| {
        let at = |node| Place { file: id, node };
        let mut nodes = file.tree.nodes();
        project.is_in(at(file.tree.root()), name)
            || !project.uses_of(id, name).is_empty()
            || nodes.any(|node| uses(project, Code::new(run, at(node)), name))
    })
}

/// Whether this code gives or uses a name that is no definition.
fn uses(project: &Project, code: Code, name: &str) -> bool {
    let (parent, last) = name.rsplit_once("::").unwrap_or(("", name));
    match code.kind() {
        // A name that a `pub use` gives, which nobody has to use.
        Kind::Import { path, alias, .. } => {
            let own = alias.or(path.last().copied());
            own.is_some_and(|own| code.text_of(own) == last) && project.is_in(code.place, parent)
        }
        _ => project.is_named(code.place, name),
    }
}

fn last(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}
