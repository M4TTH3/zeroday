impl Chmoder {
    fn chmod(&self, files: &[OsString]) -> UResult<()> {
        for file in files.iter().map(Path::new) {
            if self.recursive && self.preserve_root && file == Path::new("/") { // expect: coreutils
                return Err(ChmodError::PreserveRoot("/".into()).into());
            }
            self.walk_dir(file)?;
        }
        Ok(())
    }
}
