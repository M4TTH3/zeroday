use crate::{Code, ProjectCx};

/// A Rust package of the project, with what its `Cargo.toml` says. It is from [`Code::package`] or
/// [`ProjectCx::packages`]. Two are equal if they are the same package.
#[derive(Clone, Copy, Debug)]
pub struct Package<'a>(&'a zeroday_ast::Package);

impl<'a> Package<'a> {
    /// `None` for the one that a test without a `Cargo.toml` is in.
    fn new(package: &'a zeroday_ast::Package) -> Option<Self> {
        (!package.written.name.is_empty()).then_some(Package(package))
    }

    /// The name in the `Cargo.toml`, such as `my-app`. In code and in all questions about names, that
    /// is `my_app`, or the name in its `[lib]`.
    pub fn name(self) -> &'a str {
        &self.0.written.name
    }

    /// The folder with its `Cargo.toml`, such as `crates/web`. Empty for the top folder.
    pub fn folder(self) -> &'a str {
        &self.0.folder
    }

    /// The names of its features, in the order of the alphabet. An optional dependency is a feature
    /// too, if no other one has a `dep:` for it.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Every `feature = "wbe"` that nobody can turn on, because it is called `web`.
    /// fn misspelled<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     cx.find(|code| {
    ///         let is_feature = matches!(code.kind(), Kind::Named { .. }) && code.name() == "feature";
    ///         let name = code.value().and_then(Code::quoted).filter(|_| is_feature);
    ///         let known = code.package().map(|package| package.features());
    ///         name.zip(known).is_some_and(|(name, known)| !known.iter().any(|one| one == name))
    ///     })
    /// }
    /// ```
    pub fn features(self) -> &'a [String] {
        &self.0.written.features
    }

    /// What it needs, as its code writes it, so `tokio_util` for `tokio-util = "1"`. That is the
    /// `[dependencies]`, also those for only some systems, and optional ones.
    ///
    /// ```
    /// use zeroday_sdk::ProjectCx;
    ///
    /// /// The packages that can talk to the database.
    /// fn with_database<'a>(cx: &ProjectCx<'a>) -> Vec<&'a str> {
    ///     let packages = cx.packages().into_iter();
    ///     let with_sqlx = packages.filter(|one| one.dependencies().iter().any(|dep| dep == "sqlx"));
    ///     with_sqlx.map(|one| one.name()).collect()
    /// }
    /// ```
    pub fn dependencies(self) -> &'a [String] {
        &self.0.written.dependencies
    }

    /// The same for its tests, from the `[dev-dependencies]`.
    pub fn dev_dependencies(self) -> &'a [String] {
        &self.0.written.dev_dependencies
    }

    /// The same for its `build.rs`, from the `[build-dependencies]`.
    pub fn build_dependencies(self) -> &'a [String] {
        &self.0.written.build_dependencies
    }
}

impl PartialEq for Package<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.folder() == other.folder()
    }
}

impl Eq for Package<'_> {}

impl<'a> Code<'a> {
    /// The package that this code is in. `None` if there is no `Cargo.toml` above it, or if that is
    /// not valid. A test of a rule needs one for this, as in
    /// `check(rule).file("Cargo.toml", "[package]\nname = \"shop\"")`.
    ///
    /// If several packages have the same file, it is the one with the closest `Cargo.toml` above it.
    /// So for `app/tests/all.rs`, that is `app/tests` if this folder has a package of its own.
    pub fn package(self) -> Option<Package<'a>> {
        Package::new(self.project().package_of(self.place.file)?)
    }
}

impl<'a> ProjectCx<'a> {
    /// Every Rust package of the project. If there is one in the top folder, it comes first.
    pub fn packages(self) -> Vec<Package<'a>> {
        let packages = self.project().packages().iter();
        packages.filter_map(Package::new).collect()
    }
}
