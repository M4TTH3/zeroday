use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::request::hash;
use crate::{Answers, Request};

/// Answers nobody used for this long are deleted.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Saved answers, one file for each. A problem with a file only means that Jev
/// is asked again, so nothing here fails.
pub struct Cache {
    folder: Option<PathBuf>,
    /// The address of the model that gave the answers. Another one may think
    /// something else.
    address: String,
}

impl Cache {
    /// Keeps the answers from one address in a folder.
    pub fn at(folder: &Path, address: &str) -> Self {
        Cache {
            folder: Some(folder.join("answers")),
            address: address.to_owned(),
        }
    }

    /// Keeps nothing.
    pub fn none() -> Self {
        Cache {
            folder: None,
            address: String::new(),
        }
    }

    /// The answers to a request.
    pub(crate) fn load(&self, request: &Request) -> Option<Answers> {
        let path = self.path(request)?;
        let answers = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
        if !request.accepts(&answers) {
            return None;
        }
        // Remembers that it was used. Once a day is enough.
        let day = Duration::from_secs(24 * 60 * 60);
        if age(&path).is_some_and(|age| age > day)
            && let Ok(file) = fs::File::options().append(true).open(path)
        {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(answers)
    }

    pub(crate) fn save(&self, request: &Request, answers: &Answers) {
        let _ = self.try_save(request, answers);
    }

    fn try_save(&self, request: &Request, answers: &Answers) -> Option<()> {
        let path = self.path(request)?;
        let folder = path.parent()?;
        fs::create_dir_all(folder).ok()?;
        // Renaming is one step, so another scan never sees half a file.
        let mut file = tempfile::NamedTempFile::new_in(folder).ok()?;
        file.write_all(&serde_json::to_vec(answers).ok()?).ok()?;
        file.persist(path).ok()?;
        Some(())
    }

    /// Deletes answers that nobody used for 30 days. Touches nothing that is not
    /// an answer, and follows no links.
    pub fn clean(&self) {
        let Some(folder) = &self.folder else {
            return;
        };
        for part in entries(folder).filter(|part| part.file_type().is_ok_and(|t| t.is_dir())) {
            for file in entries(&part.path()) {
                let is_answer = file.file_type().is_ok_and(|kind| kind.is_file())
                    && file.file_name().to_str().is_some_and(is_answer_name);
                if is_answer && age(&file.path()).is_some_and(|age| age > MAX_AGE) {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
    }

    fn path(&self, request: &Request) -> Option<PathBuf> {
        let name = hash(&format!("{}\n{}", self.address, request.fingerprint()));
        let folder = self.folder.as_ref()?.join(&name[..2]);
        Some(folder.join(format!("{name}.json")))
    }
}

fn entries(folder: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(folder).into_iter().flatten().flatten()
}

fn is_answer_name(name: &str) -> bool {
    let name = name.strip_suffix(".json");
    name.is_some_and(|name| name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn age(path: &Path) -> Option<Duration> {
    fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

#[cfg(test)]
mod tests {
    use zeroday_sdk::Question;

    use super::*;
    use crate::evidence::Evidence;

    fn make_old(path: &Path, days: u64) {
        let time = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        let file = fs::File::options().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    /// A cache, and the folder it is in, which is deleted at the end.
    fn cache() -> (tempfile::TempDir, Cache) {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path(), "https://a");
        (folder, cache)
    }

    fn request(code: &str) -> Request {
        let evidence = Evidence::of([("matched", code.to_owned())]);
        Request::new("m", evidence, &[Question::new("a", "?", true)])
    }

    fn yes() -> Answers {
        Answers::from([("a".into(), 0.123456789)])
    }

    #[test]
    fn answers_come_back() {
        let (folder, cache) = cache();
        assert_eq!(cache.load(&request("x")), None);
        cache.save(&request("x"), &yes());
        assert_eq!(cache.load(&request("x")), Some(yes()));
        assert_eq!(cache.load(&request("y")), None);
        let other = Cache::at(folder.path(), "https://b");
        assert_eq!(other.load(&request("x")), None, "somebody else answered");
    }

    #[test]
    fn odd_answers_are_ignored() {
        let (_folder, cache) = cache();
        let request = request("x");
        cache.save(&request, &yes());
        for text in [
            "{\"a\": 0.",
            "{\"a\": 1.5}",
            "{\"b\": 0.9}",
            "{\"a\": 0.9, \"b\": 0.9}",
            "{}",
        ] {
            fs::write(cache.path(&request).unwrap(), text).unwrap();
            assert_eq!(cache.load(&request), None, "{text}");
        }
    }

    #[test]
    fn unused_answers_are_deleted() {
        let (_folder, cache) = cache();
        for code in ["x", "y", "z", "last month"] {
            cache.save(&request(code), &yes());
        }
        make_old(&cache.path(&request("last month")).unwrap(), 29);
        make_old(&cache.path(&request("x")).unwrap(), 31);
        make_old(&cache.path(&request("y")).unwrap(), 31);
        cache.load(&request("y"));
        cache.clean();
        assert_eq!(cache.load(&request("x")), None);
        assert!(cache.load(&request("y")).is_some(), "using it keeps it");
        assert!(cache.load(&request("z")).is_some());
        assert!(cache.load(&request("last month")).is_some());
    }

    #[test]
    fn cleaning_deletes_nothing_else() {
        let (folder, cache) = cache();
        cache.save(&request("x"), &yes());
        let answer = cache.path(&request("x")).unwrap();
        let note = answer.with_file_name("notes.json");
        fs::write(&note, "").unwrap();
        make_old(&note, 31);

        let photos = tempfile::tempdir().unwrap();
        let photo = photos.path().join(answer.file_name().unwrap());
        fs::write(&photo, "").unwrap();
        make_old(&photo, 31);
        #[cfg(unix)]
        std::os::unix::fs::symlink(photos.path(), folder.path().join("answers/link")).unwrap();

        cache.clean();
        assert!(note.exists() && photo.exists());
    }
}
