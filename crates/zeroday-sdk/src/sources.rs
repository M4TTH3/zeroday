use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use zeroday_ast::{FileId, Leads, Project};

use crate::{Texts, secrets};

/// Everything a scan reads.
pub struct Sources<'a> {
    project: &'a Project,
    texts: &'a dyn Texts,
    /// The secrets in each Rust file, found the first time somebody asks.
    secrets: Vec<OnceLock<Vec<Range<usize>>>>,
    /// Which functions lead to a name, and whether that has to be sure. Rules ask this
    /// for one function after another.
    leads: Mutex<HashMap<(String, bool), SharedLeads>>,
}

/// Every thread that asks gets the same ones.
type SharedLeads = Arc<OnceLock<Leads>>;

/// A file and the secrets in it.
pub struct Opened<'a> {
    /// The whole file.
    pub text: Cow<'a, str>,
    /// Where its secrets are, from top to bottom.
    pub secrets: Cow<'a, [Range<usize>]>,
}

impl<'a> Sources<'a> {
    /// Prepares the files of a project.
    pub fn new(project: &'a Project, texts: &'a dyn Texts) -> Self {
        Sources {
            project,
            texts,
            secrets: project.files().map(|_| OnceLock::new()).collect(),
            leads: Mutex::default(),
        }
    }

    /// Which functions lead to something with this name. `find` works it out the
    /// first time.
    pub(crate) fn leads_to(
        &self,
        name: &str,
        is_sure: bool,
        find: impl FnOnce() -> Leads,
    ) -> SharedLeads {
        let mut all = self.leads.lock().unwrap_or_else(PoisonError::into_inner);
        let leads = Arc::clone(all.entry((name.to_owned(), is_sure)).or_default());
        drop(all);
        leads.get_or_init(find);
        leads
    }

    /// The Rust files.
    pub fn project(&self) -> &'a Project {
        self.project
    }

    /// Every file as plain text.
    pub fn texts(&self) -> &'a dyn Texts {
        self.texts
    }

    /// Where the secrets in a Rust file are.
    pub fn secrets(&self, file: FileId) -> &[Range<usize>] {
        let tree = &self.project.file(file).tree;
        self.secrets[file.index()].get_or_init(|| secrets::find_in_code(tree))
    }

    /// Opens any file. This is slow for files that are not Rust.
    pub fn open(&self, path: &str) -> Option<Opened<'_>> {
        if let Some(file) = self.project.find(path) {
            return Some(Opened {
                text: self.project.file(file).tree.source().into(),
                secrets: self.secrets(file).into(),
            });
        }
        let text = self.texts.read(path)?;
        let secrets = secrets::find(&text);
        Some(Opened {
            text: text.into(),
            secrets: secrets.into(),
        })
    }
}

impl Opened<'_> {
    /// Hides every secret of this file in a text about it.
    pub fn hide_in(&self, text: &str) -> String {
        let mut secrets: Vec<&str> = self.secrets.iter().map(|s| &self.text[s.clone()]).collect();
        // A long one first, because it can have a short one in it.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        secrets.dedup();
        let hide = |text: String, secret: &str| match text.contains(secret) {
            true => text.replace(secret, &secrets::describe(secret)),
            false => text,
        };
        secrets.into_iter().fold(text.to_owned(), hide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_in_another_secret_is_hidden() {
        let text = "abcdef abc";
        let file = Opened {
            text: text.into(),
            secrets: vec![0..6, 7..10].into(),
        };
        assert_eq!(
            file.hide_in("abcdef and abc"),
            "<hidden, 6 letters> and <hidden, 3 letters>"
        );
    }
}
