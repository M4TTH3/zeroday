//! The library files of the user, next to our own.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use serde::Serialize;
use zeroday_ast::{Libraries, Library, Project};

use crate::problem::{Problem, list};

/// All library files of a scan.
pub struct LibraryFiles {
    /// As they are written, also if not all of it counts.
    yours: Vec<Library>,
    all: Arc<Libraries>,
}

/// What the manifest says about one file of the user.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LibraryInfo {
    name: &'static str,
    /// How many calls it describes.
    calls: usize,
    /// What it says that can hide a bug.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    settings: Vec<String>,
}

impl LibraryFiles {
    /// Fails if the files of the user contradict each other.
    pub fn with(yours: Vec<Library>) -> Result<Self> {
        let all = together(yours.clone())?;
        Ok(LibraryFiles { yours, all })
    }

    /// The same, but nothing of the user that can hide a bug counts.
    pub fn strict(self) -> Result<Self> {
        let yours = self.yours.iter().cloned();
        Ok(LibraryFiles {
            all: together(yours.map(Library::strict).collect())?,
            ..self
        })
    }

    /// Everything that we know about libraries.
    pub fn all(&self) -> Arc<Libraries> {
        self.all.clone()
    }

    /// What is in the files of the user.
    pub fn infos(&self) -> Vec<LibraryInfo> {
        let infos = self.yours.iter().map(|file| LibraryInfo {
            name: file.name,
            calls: file.described().len(),
            settings: file.risky(),
        });
        infos.collect()
    }
}

fn together(yours: Vec<Library>) -> Result<Arc<Libraries>> {
    if yours.is_empty() {
        return Ok(zeroday_libraries::known());
    }
    let ours = Libraries::new(zeroday_libraries::rust());
    let all = ours.with_yours(yours).map_err(|what| anyhow!(what))?;
    Ok(Arc::new(all))
}

/// Calls in the files of the user that the project does not have, which can be a typo.
pub fn unused(project: &Project) -> Vec<Problem> {
    let mut unused: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (file, call) in zeroday_sdk::unused_calls(project) {
        unused.entry(file).or_default().push(call.to_owned());
    }
    let problems = unused.into_iter().map(|(file, calls)| {
        Problem::anywhere(format!(
            "the library file {file} describes calls that nothing in the project has. Is it a \
             typo? {}",
            list(calls)
        ))
    });
    problems.collect()
}
