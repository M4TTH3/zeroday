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
    /// Reads the settings. `repo` is the code we do not trust, if there is any.
    pub fn read(cache: Option<&Path>, repo: Option<&Path>) -> Result<Self> {
        let setting = |name| env::var(name).ok().filter(|value| !value.trim().is_empty());
        let url = setting("ZERODAY_API_URL").unwrap_or_else(|| Jev::URL.to_owned());
        let jev = setting("ZERODAY_API_KEY").map(|key| Jev::new(&url, &key));
        let folder = cache.map(Path::to_owned).or_else(usual_folder);
        let cache = match folder {
            Some(folder) if repo.is_some_and(|repo| is_inside(&folder, repo)) => bail!(
                "saved answers cannot be in {}, because that is inside the repo and anybody could \
                 add a fake one. Choose another folder with --cache or XDG_CACHE_HOME",
                folder.display()
            ),
            Some(folder) => Cache::at(&folder, &url),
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

/// Whether a folder is in a repo, also if it does not exist yet or a link
/// leads there.
fn is_inside(folder: &Path, repo: &Path) -> bool {
    let Ok(folder) = std::path::absolute(folder) else {
        return true;
    };
    let real = folder.ancestors().find_map(|part| part.canonicalize().ok());
    folder.starts_with(repo) || real.is_none_or(|real| real.starts_with(repo))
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
