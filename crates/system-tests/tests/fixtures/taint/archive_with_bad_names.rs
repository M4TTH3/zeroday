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
