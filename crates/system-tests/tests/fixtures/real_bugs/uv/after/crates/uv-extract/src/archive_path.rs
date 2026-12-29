pub struct SanitizedArchivePath(PathBuf);

impl SanitizedArchivePath {
    pub fn from_archive_member(name: &str) -> Result<Option<Self>, Error> {
        let mut path = PathBuf::new();
        for part in Path::new(name).components() {
            match part {
                Component::Prefix(_) | Component::RootDir => return Ok(None),
                Component::ParentDir if !path.pop() => return Ok(None),
                Component::ParentDir | Component::CurDir => {}
                Component::Normal(part) => path.push(part),
            }
        }
        // `a/../C:b` has no drive, but what is left of it does.
        if let Some(Component::Prefix(_) | Component::RootDir) = path.components().next() {
            return Ok(None);
        }
        Ok(Some(Self(path)))
    }

    pub fn join_to(&self, target: &Path) -> PathBuf {
        target.join(&self.0)
    }
}
