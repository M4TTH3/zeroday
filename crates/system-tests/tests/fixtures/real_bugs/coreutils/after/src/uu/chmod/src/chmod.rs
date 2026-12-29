impl Chmoder {
    fn chmod(&self, files: &[OsString]) -> UResult<()> {
        for file in files.iter().map(Path::new) {
            if self.recursive && self.preserve_root && Self::is_root(file) {
                return Err(ChmodError::PreserveRoot("/".into()).into());
            }
            self.walk_dir(file)?;
        }
        Ok(())
    }

    fn is_root(file: &Path) -> bool {
        std::fs::canonicalize(file).is_ok_and(|real| real == Path::new("/"))
    }
}
