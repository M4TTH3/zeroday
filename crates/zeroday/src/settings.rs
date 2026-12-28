//! Where to ask questions, and where to keep the answers.

use std::env;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use zeroday_triage::{Cache, Jev, Triage};

/// Everything needed to ask Jev.
pub struct Settings {
    /// Is missing if there is no key. Saved answers still work then.
    jev: Option<Jev>,
    model: String,
    cache: Cache,
}

impl Settings {
    /// Reads the settings. `scanned` is the folder we scan, if there is one.
    pub fn read(cache: Option<&Path>, scanned: Option<&Path>) -> Result<Self> {
        let setting = |name| env::var(name).ok().filter(|value| !value.trim().is_empty());
        let url = setting("ZERODAY_API_URL").unwrap_or_else(|| Jev::URL.to_owned());
        let jev = setting("ZERODAY_API_KEY").map(|key| Jev::new(&url, &key));
        let folder = cache.map(Path::to_owned).or_else(usual_folder);
        let cache = match folder {
            Some(folder) if scanned.is_some_and(|scanned| is_inside(&folder, scanned)) => bail!(
                "saved answers cannot be in {}, because that is inside the scanned folder and \
                 anybody could add a fake one. Choose another folder with --cache",
                folder.display()
            ),
            Some(folder) => Cache::at(&folder),
            None => Cache::none(),
        };
        cache.clean();
        Ok(Settings {
            jev: jev.transpose().map_err(|what| anyhow!(what))?,
            model: setting("ZERODAY_MODEL").unwrap_or_else(|| Jev::MODEL.to_owned()),
            cache,
        })
    }

    pub fn triage(&self) -> Triage<'_> {
        Triage {
            judge: match &self.jev {
                Some(jev) => Ok(jev),
                None => Err("ZERODAY_API_KEY is not set"),
            },
            model: &self.model,
            cache: &self.cache,
        }
    }
}

/// Such as `~/.cache/zeroday`.
fn usual_folder() -> Option<PathBuf> {
    let folder = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let caches = folder("XDG_CACHE_HOME")
        .or_else(|| Some(folder("HOME")?.join(".cache")))
        .or_else(|| folder("LOCALAPPDATA"))?;
    Some(caches.join("zeroday"))
}

/// Whether a folder is in `scanned`, also if it does not exist yet or a link
/// leads there.
fn is_inside(folder: &Path, scanned: &Path) -> bool {
    let Ok(folder) = std::path::absolute(folder) else {
        return true;
    };
    let real = folder.ancestors().find_map(|part| part.canonicalize().ok());
    folder.starts_with(scanned) || real.is_none_or(|real| real.starts_with(scanned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_inside_the_repo_are_found() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let repo = root.join("repo");
        std::fs::create_dir(&repo).unwrap();
        assert!(is_inside(&repo.join("new/cache"), &repo));
        assert!(!is_inside(&root.join("cache"), &repo));
        assert!(!is_inside(&root.join("repo-cache"), &repo));
    }

    #[cfg(unix)]
    #[test]
    fn links_into_the_repo_are_found() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let repo = root.join("repo");
        std::fs::create_dir(&repo).unwrap();
        std::os::unix::fs::symlink(&repo, root.join("link")).unwrap();
        assert!(is_inside(&root.join("link/cache"), &repo));
    }
}
