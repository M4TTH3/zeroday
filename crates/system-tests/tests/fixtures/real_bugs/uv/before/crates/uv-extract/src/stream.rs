use crate::archive_path::SanitizedArchivePath;

pub async fn unzip_inner(reader: impl AsyncRead, target: &Path) -> Result<(), Error> {
    let mut zip = async_zip::base::read::stream::ZipFileReader::new(reader);
    while let Some(mut entry) = zip.next_with_entry().await? {
        let name = entry.reader().entry().filename().as_str()?;
        let Some(path) = SanitizedArchivePath::from_archive_member(name)? else {
            return Err(Error::BadName);
        };
        let mut file = File::create(path.join_to(target)).await?; // expect: archive-path
        tokio::io::copy(entry.reader_mut(), &mut file).await?;
        zip = entry.skip().await?;
    }
    Ok(())
}
