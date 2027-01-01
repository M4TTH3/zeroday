//! The library files of the user, next to our own.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use serde::Serialize;
use zeroday_ast::{Libraries, Library, Project};
use zeroday_sdk::{Mistake, Wrong};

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
            calls: file.described().len() + file.macros().len(),
            settings: file.risky(),
        });
        infos.collect()
    }
}

fn together(yours: Vec<Library>) -> Result<Arc<Libraries>> {
    if yours.is_empty() {
        return Ok(zeroday_libraries::known());
    }
    let language = zeroday_rust::language();
    if let Some(what) = yours.iter().find_map(|file| file.wrong_code(language)) {
        return Err(anyhow!(what));
    }
    let ours = Libraries::new(zeroday_libraries::rust());
    let all = ours.with_yours(yours).map_err(|what| anyhow!(what))?;
    Ok(Arc::new(all))
}

/// What does nothing in the files of the user, or something else than they think.
pub fn mistakes(project: &Project) -> Vec<Problem> {
    // Those with the same mistake go into one line.
    let mut all: BTreeMap<(&str, &str), Vec<String>> = BTreeMap::new();
    for Mistake { file, name, what } in zeroday_sdk::mistakes(project) {
        let (text, name) = match what {
            Wrong::NoCall => (
                "describes calls that nothing in the project has. Is it a typo?",
                name.to_owned(),
            ),
            Wrong::NoType => (
                "has harmless types that nothing in the project has. Is it a typo?",
                name.to_owned(),
            ),
            Wrong::NeverSure(calls) => (
                "describes calls that zeroday never finds for sure, so they may not count. Use the \
                 name that the code imports, or write down the type of the value.",
                match calls {
                    1 => format!("{name} may be 1 call"),
                    _ => format!("{name} may be {calls} calls"),
                },
            ),
            Wrong::SeveralPackages => (
                "describes names that several packages have, so they do not count. Write the name of \
                 the package and not `crate`.",
                name.to_owned(),
            ),
            Wrong::NoArgument(number) => (
                "has numbers of arguments that no call has. The first one is 0, and for a method \
                 that is the value before the dot.",
                format!("{name} has no argument {number}"),
            ),
            Wrong::OnlyFunction => (
                "describes functions with `method`, so the numbers of their arguments may be wrong. \
                 Use `call`.",
                name.to_owned(),
            ),
            Wrong::OnlyMethod => (
                "describes methods with `call`, so the numbers of their arguments may be wrong. Use \
                 `method`, where 0 is the value before the dot.",
                name.to_owned(),
            ),
            Wrong::OnlyMacro => (
                "describes macros without the `!` at the end, so they do not count.",
                name.to_owned(),
            ),
            Wrong::ClientItself => (
                "says that the client itself is dangerous. Argument 0 is the value before the dot, and \
                 the first one in the brackets is 1.",
                name.to_owned(),
            ),
            Wrong::NotDone(concept) => (
                "takes away dangers that zeroday does not see there, so this does nothing.",
                format!("{name} has does_not({})", concept.name()),
            ),
            Wrong::NobodyDoes(concept) => (
                "makes something safe for what no call in a library file does, so this does \
                 nothing. Is it a typo?",
                format!("{name} has safe_for({})", concept.name()),
            ),
            Wrong::UnknownType(ty) => (
                "gives types that neither the code nor a library file knows. Is it a typo?",
                format!("{name} gives {ty}"),
            ),
            Wrong::OwnType => (
                "says what type your own code gives, where that does not count. zeroday reads it \
                 there.",
                name.to_owned(),
            ),
            Wrong::OtherInputs(calls) => (
                "describes macros with another number of inputs than the code has, so there it does \
                 not count. Write `..` after the last input if there can be several.",
                match calls {
                    1 => format!("{name} in 1 place"),
                    _ => format!("{name} in {calls} places"),
                },
            ),
            Wrong::SaidTwice(other) => (
                "says two things about one call that has two names. Only what both say can hide \
                 something.",
                format!("{name} is also {other}"),
            ),
        };
        all.entry((file, text)).or_default().push(name);
    }
    let problems = all.into_iter().map(|((file, text), names)| {
        Problem::anywhere(format!("the library file {file} {text} {}", list(names)))
    });
    problems.collect()
}
