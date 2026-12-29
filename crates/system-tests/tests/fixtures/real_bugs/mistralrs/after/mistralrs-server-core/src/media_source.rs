/// Where the name of a file comes from.
#[derive(Clone, Copy)]
pub enum Origin {
    Server,
    CommandLine,
}

pub async fn load_media_source(source: &str, from: Origin) -> Result<Vec<u8>, Error> {
    if source.starts_with("data:") {
        return Ok(DataUrl::process(source)?.decode_to_vec()?.0);
    }
    if !matches!(from, Origin::CommandLine) {
        return Err(Error::NoFilesFromAServer);
    }
    let mut bytes = Vec::new();
    File::open(source).await?.read_to_end(&mut bytes).await?; // expect: path-traversal
    Ok(bytes)
}
