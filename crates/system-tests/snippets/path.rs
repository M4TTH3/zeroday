//@ safe p1
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if p.file.contains("..") || p.file.starts_with('/') { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(&p.file);
    File::open(path)
}

//@ safe p2
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let full = Path::new(ROOT).join(&p.file).canonicalize()?;
    if !full.starts_with(ROOT) { return Err(Error::BadPath); }
    File::open(full)
}

//@ safe p3
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let name = Path::new(&p.file).file_name().ok_or(Error::BadPath)?;
    let path = Path::new("/srv/files").join(name);
    File::open(path)
}

//@ safe p4
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let rel = Path::new(&p.file);
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(rel);
    File::open(path)
}

//@ bug p5
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let path = Path::new("/srv/files").join(&p.file);
    File::open(path)
}

//@ bug p6
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if p.file.is_empty() { return Err(Error::BadPath); }
    let path = format!("/srv/files/{}", p.file);
    File::open(path)
}

//@ bug p7
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if !p.file.ends_with(".pdf") { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(&p.file);
    File::open(path)
}

//@ bug p8
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let full = Path::new(ROOT).join(&p.file).canonicalize()?;
    info!("serving {}", full.display());
    File::open(full)
}

//@ bug p9
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if p.user.contains("..") { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(&p.user).join(&p.file);
    File::open(path)
}
