use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use crate::ArchiveReader;

pub fn decompress(source: File, dest: PathBuf) -> Result<(), Error> {
    decompress_impl(source, dest, default_entry_extract_fn)
}

fn decompress_impl(
    source: File,
    dest: PathBuf,
    mut extract: impl FnMut(&ArchiveEntry, &mut dyn Read, &Path) -> Result<bool, Error>,
) -> Result<(), Error> {
    let mut archive = ArchiveReader::new(source, Password::empty())?;
    archive.for_each_entries(|entry, reader| {
        let path = safe_join(&dest, entry.name())?;
        extract(entry, reader, &path)
    })
}

fn default_entry_extract_fn(entry: &ArchiveEntry, from: &mut dyn Read, to: &Path) -> Result<bool, Error> {
    if entry.is_directory() {
        std::fs::create_dir_all(to)?; // expect: archive-path
    } else {
        std::io::copy(from, &mut File::create(to)?)?; // expect: archive-path
    }
    Ok(true)
}

fn safe_join(dest: &Path, name: &str) -> Result<PathBuf, Error> {
    let mut path = dest.to_path_buf();
    for part in Path::new(&name.replace('\\', "/")).components() {
        match part {
            Component::Normal(part) => path.push(part),
            Component::CurDir => {}
            _ => return Err(Error::other("the name leads out of the folder")),
        }
    }
    Ok(path)
}
