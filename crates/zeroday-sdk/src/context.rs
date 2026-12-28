use zeroday_ast::{FileId, Kind, Place, Project};

use crate::text::{self, TextHit, Texts};
use crate::{Code, Route};

/// The whole project, for rules that need more than one file.
#[derive(Clone, Copy)]
pub struct ProjectCx<'a> {
    project: &'a Project,
    texts: &'a dyn Texts,
}

impl<'a> ProjectCx<'a> {
    /// Only the scanner needs this.
    pub fn new(project: &'a Project, texts: &'a dyn Texts) -> Self {
        ProjectCx { project, texts }
    }

    /// Every Rust file.
    pub fn files(self) -> impl Iterator<Item = FileCx<'a>> {
        let files = self.project.files();
        files.map(move |(file, _)| FileCx { all: self, file })
    }

    /// Like [`FileCx::calls`], in every file.
    pub fn calls(self, name: &str) -> Vec<Code<'a>> {
        self.files().flat_map(|file| file.calls(name)).collect()
    }

    /// Like [`FileCx::uses_of`], in every file.
    pub fn uses_of(self, name: &str) -> Vec<Code<'a>> {
        self.files().flat_map(|file| file.uses_of(name)).collect()
    }

    /// Recursion. Each result is a circle of calls that leads back to its start.
    ///
    /// Only sure calls are followed, such as `f()`, `Type::f()` and `self.f()`.
    /// Recursion through `other.f()` can be missed.
    pub fn call_loops(self) -> Vec<Route<'a>> {
        let circles = self.project.calls().loops().into_iter();
        circles
            .map(|calls| Route::new(self.project, calls))
            .collect()
    }

    /// Whether a function ends up calling something with this name, directly or
    /// through other functions of the project.
    pub fn reaches(self, function: Code<'a>, name: &str) -> bool {
        self.route_to(function, name).is_some()
    }

    /// The calls that lead from a function to something with this name.
    pub fn route_to(self, function: Code<'a>, name: &str) -> Option<Route<'a>> {
        let wanted = |place: Place| {
            let call = Code {
                project: self.project,
                place,
            };
            call.is_named(name) || call.name() == name
        };
        let calls = self.project.calls().find(function.place, wanted)?;
        Some(Route::new(self.project, calls))
    }

    /// Every place a text appears, in any kind of file.
    ///
    /// `files` says which files, such as `migrations/*.sql` or `**/*.toml`.
    /// `pattern` is a [regular expression](https://docs.rs/regex). A mistake in
    /// either one is a panic, and shows up as a crashed rule.
    pub fn find_text(self, files: &str, pattern: &str) -> Vec<TextHit> {
        text::find(self.project, self.texts, files, pattern)
    }
}

/// One Rust file.
#[derive(Clone, Copy)]
pub struct FileCx<'a> {
    all: ProjectCx<'a>,
    file: FileId,
}

impl<'a> FileCx<'a> {
    /// The project the file is in.
    pub fn project(self) -> ProjectCx<'a> {
        self.all
    }

    /// Its path from the top of the project, such as `src/main.rs`.
    pub fn path(self) -> &'a str {
        &self.all.project.file(self.file).path
    }

    /// The whole file as code. Use this for anything unusual.
    pub fn code(self) -> Code<'a> {
        let project = self.all.project;
        let node = project.file(self.file).tree.root();
        Code {
            project,
            place: Place {
                file: self.file,
                node,
            },
        }
    }

    /// Every call to a method with this name, such as `unwrap`. This goes by
    /// name only, because the type is often not known.
    pub fn method_calls(self, name: &str) -> Vec<Code<'a>> {
        self.find(|code| matches!(code.kind(), Kind::MethodCall { .. }) && code.name() == name)
    }

    /// Every call to a function, such as `sqlx::query`, also if it was imported
    /// under another name.
    ///
    /// The end of the full name has to match, so `query` finds it too. Start
    /// with `crate::` for a function of your own project.
    pub fn calls(self, name: &str) -> Vec<Code<'a>> {
        self.find(|code| {
            matches!(code.kind(), Kind::Call { .. } | Kind::MethodCall { .. })
                && code.is_named(name)
        })
    }

    /// Every use of a macro, such as `println`. Names work like in
    /// [`FileCx::calls`].
    pub fn macros(self, name: &str) -> Vec<Code<'a>> {
        self.find(|code| matches!(code.kind(), Kind::Macro { .. }) && code.is_named(name))
    }

    /// Every place that uses a library or module, such as `stripe` or
    /// `crate::db`, with or without an import line.
    ///
    /// What comes in through an import is reported at the import only.
    pub fn uses_of(self, name: &str) -> Vec<Code<'a>> {
        let project = self.all.project;
        let names = &project.file(self.file).names;
        self.find(|code| {
            matches!(
                code.kind(),
                Kind::Path { .. } | Kind::NamedType { .. } | Kind::Import { .. }
            ) && !names.is_through_import(code.place.node)
                && code
                    .full_names()
                    .iter()
                    .any(|full| project.name_starts_with(full, name))
        })
    }

    /// Every function and method, including those that are only declared.
    pub fn functions(self) -> Vec<Code<'a>> {
        self.find(|code| matches!(code.kind(), Kind::Function { .. }))
    }

    /// Every struct, enum, union and trait.
    pub fn types(self) -> Vec<Code<'a>> {
        self.find(|code| matches!(code.kind(), Kind::TypeDef { .. } | Kind::Interface { .. }))
    }

    /// All code in the file that `wanted` accepts, from top to bottom.
    pub fn find(self, mut wanted: impl FnMut(Code<'a>) -> bool) -> Vec<Code<'a>> {
        self.code().inside().filter(|&code| wanted(code)).collect()
    }

    /// Whether some code is only compiled for tests.
    pub fn is_test_code(self, code: Code<'a>) -> bool {
        code.is_test()
    }

    /// The type of a value, or `None` if nobody wrote it down.
    pub fn type_of(self, code: Code<'a>) -> Option<zeroday_ast::Type> {
        code.type_of()
    }

    /// Like [`ProjectCx::reaches`].
    pub fn reaches(self, function: Code<'a>, name: &str) -> bool {
        self.all.reaches(function, name)
    }
}
