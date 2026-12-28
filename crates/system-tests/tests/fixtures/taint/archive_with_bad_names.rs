use std::fs::File;
use std::path::Path;

pub fn unpack(mut archive: zip::ZipArchive<File>, to: &Path) -> Result<(), Error> {
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?; // route: archive-path
        let path = to.join(file.name()); // route: archive-path
        std::io::copy(&mut file, &mut File::create(path)?)?; // expect: archive-path
    }
    Ok(())
}

pub fn unpack_safely(mut archive: zip::ZipArchive<File>, to: &Path) -> Result<(), Error> {
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let path = to.join(file.enclosed_name().ok_or(Error::BadName)?);
        std::io::copy(&mut file, &mut File::create(path)?)?;
    }
    Ok(())
}

pub fn unpack_tar(mut archive: tar::Archive<File>, to: &Path) -> Result<(), Error> {
    for entry in archive.entries()? { // route: archive-path
        let mut entry = entry?; // route: archive-path
        entry.unpack(to.join(entry.path()?))?; // expect: archive-path
    }
    Ok(())
}

pub fn unpack_7z(data: File, to: &Path) -> Result<(), Error> {
    let mut archive = sevenz_rust2::ArchiveReader::new(data, Password::empty())?; // route: archive-path
    archive.for_each_entries(|entry, reader| { // route: archive-path
        std::io::copy(reader, &mut File::create(to.join(entry.name()))?)?; // expect: archive-path
        Ok(true)
    })
}
