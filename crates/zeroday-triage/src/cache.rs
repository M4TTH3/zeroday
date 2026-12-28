use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::Answers;

/// Answers nobody used for this long are deleted.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Saved answers, one file for each. A problem with a file only means that Jev
/// is asked again, so nothing here fails.
pub struct Cache {
    folder: Option<PathBuf>,
}

impl Cache {
    /// Keeps answers in a folder.
    pub fn at(folder: &Path) -> Self {
        Cache {
            folder: Some(folder.join("answers")),
        }
    }

    /// Keeps nothing.
    pub fn none() -> Self {
        Cache { folder: None }
    }

    /// The answers to a request, by its fingerprint.
    pub(crate) fn load(&self, fingerprint: &str) -> Option<Answers> {
        let path = self.path(fingerprint)?;
        let answers = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
        // Remembers that it was used. Once a day is enough.
        let day = Duration::from_secs(24 * 60 * 60);
        if age(&path).is_some_and(|age| age > day)
            && let Ok(file) = fs::File::options().append(true).open(path)
        {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(answers)
    }

    pub(crate) fn save(&self, fingerprint: &str, answers: &Answers) {
        let _ = self.try_save(fingerprint, answers);
    }

    fn try_save(&self, fingerprint: &str, answers: &Answers) -> Option<()> {
        let path = self.path(fingerprint)?;
        let folder = path.parent()?;
        fs::create_dir_all(folder).ok()?;
        // Renaming is one step, so another scan never sees half a file.
        let mut file = tempfile::NamedTempFile::new_in(folder).ok()?;
        file.write_all(&serde_json::to_vec(answers).ok()?).ok()?;
        file.persist(path).ok()?;
        Some(())
    }

    /// Deletes answers that nobody used for 30 days.
    pub fn clean(&self) {
        let Some(folder) = &self.folder else {
            return;
        };
        let inside = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten();
        for file in inside(folder.clone()).flat_map(|folder| inside(folder.path())) {
            if age(&file.path()).is_some_and(|age| age > MAX_AGE) {
                let _ = fs::remove_file(file.path());
            }
        }
    }

    fn path(&self, fingerprint: &str) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?.join(&fingerprint[..2]);
        Some(folder.join(format!("{fingerprint}.json")))
    }
}

fn age(path: &Path) -> Option<Duration> {
    fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_old(path: &Path, days: u64) {
        let time = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        let file = fs::File::options().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn answers_come_back() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path());
        let answers = Answers::from([("a".into(), 0.123456789)]);
        assert_eq!(cache.load("abcd"), None);
        cache.save("abcd", &answers);
        assert_eq!(cache.load("abcd"), Some(answers));
        assert_eq!(cache.load("abce"), None);
    }

    #[test]
    fn damaged_file_is_ignored() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path());
        cache.save("abcd", &Answers::new());
        fs::write(cache.path("abcd").unwrap(), "{\"a\": 0.").unwrap();
        assert_eq!(cache.load("abcd"), None);
    }

    #[test]
    fn unused_answers_are_deleted() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path());
        for name in ["aaaa", "bbbb", "cccc"] {
            cache.save(name, &Answers::new());
        }
        make_old(&cache.path("aaaa").unwrap(), 31);
        make_old(&cache.path("bbbb").unwrap(), 31);
        cache.load("bbbb");
        cache.clean();
        assert_eq!(cache.load("aaaa"), None);
        assert!(cache.load("bbbb").is_some(), "using it keeps it");
        assert!(cache.load("cccc").is_some());
    }
}
