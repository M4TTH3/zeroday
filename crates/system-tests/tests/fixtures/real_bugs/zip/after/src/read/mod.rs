impl<R: Read + Seek> ZipArchive<R> {
    pub fn extract_internal(&mut self, directory: &Path) -> ZipResult<()> {
        for i in 0..self.len() {
            let mut file = self.by_index(i)?;
            let Some(path) = file.enclosed_name() else {
                return Err(invalid!("bad name"));
            };
            let path = directory.join(path);
            if file.is_symlink() {
                let mut target = Vec::new();
                file.read_to_end(&mut target)?;
                make_symlink(directory, &path, &target)?;
            }
        }
        Ok(())
    }
}

fn make_symlink(base: &Path, path: &Path, target: &[u8]) -> ZipResult<()> {
    let target = std::str::from_utf8(target)?;
    crate::path::resolve_enclosed(base, path, target)?;
    std::os::unix::fs::symlink(target, path)?; // expect: archive-path
    Ok(())
}
