use axum::extract::{Multipart, Path};
use std::fs::File;

pub fn download(
    Path(name): Path<String>, // route: path-traversal
) -> Result<File, Error> {
    let path = std::path::Path::new("uploads").join(name); // route: path-traversal
    File::open(path) // expect: path-traversal
}

pub fn download_safely(Path(name): Path<String>) -> Result<File, Error> {
    let name = std::path::Path::new(&name).file_name().ok_or(Error::BadName)?;
    File::open(std::path::Path::new("uploads").join(name))
}

pub fn link(
    Path(target): Path<String>, // route: path-traversal
) -> Result<(), Error> {
    std::os::unix::fs::symlink(target, "uploads/latest") // expect: path-traversal
}

pub fn upload(mut form: Multipart) -> Result<File, Error> {
    let name = form.next_field()?.name();
    File::create(sanitize_filename::sanitize(name))
}
