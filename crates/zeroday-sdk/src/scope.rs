use globset::{GlobBuilder, GlobMatcher};

use crate::ProjectCx;

/// The files that a rule is about. Without a setting, those are all of them.
///
/// Each setting is a file or a folder, such as `src/db`, or a pattern such as
/// `src/*/api`. A folder has everything in it, and also the file `src/db.rs`.
/// Paths start at the scanned folder.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    only: Files,
    except: Files,
}

impl Scope {
    /// Leaves out all other files, unless they are added too.
    ///
    /// # Panics
    ///
    /// If there is a mistake in the pattern, or if it is a list with commas.
    #[track_caller]
    pub fn add_only(&mut self, files: &'static str) {
        self.only.add(files);
    }

    /// Leaves out these files, even if they were added.
    ///
    /// # Panics
    ///
    /// Like [`Scope::add_only`], or if no file is left.
    #[track_caller]
    pub fn add_except(&mut self, files: &'static str) {
        assert!(
            !matches!(files.trim_end_matches('/'), "**" | "**/*"),
            "{files:?} leaves out every file"
        );
        self.except.add(files);
    }

    /// Whether a file is in it. For [`Plugin::covers`](crate::Plugin::covers).
    pub fn has(&self, path: &str) -> bool {
        (self.only.are_empty() || self.only.have(path)) && !self.except.have(path)
    }

    /// A pattern for [`ProjectCx::find_text`]. It also fits files that were left
    /// out later.
    pub fn glob(&self) -> String {
        self.only.glob()
    }

    /// A folder with a typo could hide everything. So this lists the settings of
    /// [`Scope::add_only`] in the manifest that fit no file. Call it after the rule
    /// did its work, because that shows which files it looks at.
    pub fn note_unused(&self, cx: &ProjectCx, with_tests: bool) {
        if self.only.are_empty() {
            return;
        }
        let mut paths = cx.checked_paths(with_tests);
        paths.retain(|path| !self.except.have(path));
        for &pattern in &self.only.patterns {
            let mut only = Files::default();
            only.add(pattern);
            if !paths.iter().any(|path| only.have(path)) {
                cx.note_unused("in_files", pattern);
            }
        }
    }
}

/// Files that a setting names.
#[derive(Clone, Debug, Default)]
struct Files {
    patterns: Vec<&'static str>,
    matcher: Option<GlobMatcher>,
}

impl Files {
    #[track_caller]
    fn add(&mut self, pattern: &'static str) {
        assert!(
            !pattern.contains(',') || pattern.contains('{'),
            "{pattern:?} looks like a list. Add one file or folder at a time"
        );
        self.patterns.push(match pattern.trim_end_matches('/') {
            // Next to others, `**` would only be the files at the top.
            "**" => "**/*",
            pattern => pattern,
        });
        let glob = self.glob();
        match GlobBuilder::new(&glob).literal_separator(true).build() {
            Ok(glob) => self.matcher = Some(glob.compile_matcher()),
            Err(error) => panic!("bad file pattern {pattern:?}: {}", error.kind()),
        }
    }

    fn are_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    fn have(&self, path: &str) -> bool {
        self.matcher.as_ref().is_some_and(|m| m.is_match(path))
    }

    /// One pattern for all of them, or for every file if there are none.
    fn glob(&self) -> String {
        if self.are_empty() {
            return "**/*".to_owned();
        }
        let all = self.patterns.iter();
        let all = all.map(|path| format!("{path},{path}.rs,{path}/**"));
        format!("{{{}}}", all.collect::<Vec<_>>().join(","))
    }
}
