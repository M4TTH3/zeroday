use zeroday_sdk::{
    Example, Findings, Plugin, ProjectCx, Taint, call, input_of_type, method, parse_to_number,
};

/// Reports a file or folder with a path that comes out of a zip, tar or 7z file. A
/// file in there can be called `../../.bashrc`, and then it ends up outside the
/// folder that you unpack to.
///
/// To fix it, unpack everything at once with `unpack` or `extract`, or use
/// `enclosed_name` of the zip package. That one only looks at the name. If an earlier
/// file in the zip is a link to another folder, the path still goes through it.
pub struct ArchivePath;

const STAYS_INSIDE: &str = "Does `function` make sure that the file in `matched` cannot be outside \
                            the intended folder, for example by rejecting `..`?";

/// What gives the files in an archive.
const ENTRIES: &[&str] = &[
    "async_tar::Archive::entries",
    "async_tar::Archive::entries_raw",
    "cab::FileEntry::name",
    "sevenz_rust2::ArchiveEntry::name",
    "sevenz_rust::SevenZArchiveEntry::name",
    "tar::Archive::entries",
    "tar::Archive::entries_with_seek",
    "tokio_tar::Archive::entries",
    "tokio_tar::Archive::entries_raw",
    "unrar::OpenArchive::entry",
    "zip::ZipArchive::by_index",
    "zip::ZipArchive::by_index_decrypt",
    "zip::ZipArchive::by_index_raw",
    "zip::ZipArchive::by_index_seek",
    "zip::ZipArchive::by_index_with_options",
    "zip::ZipArchive::by_name",
    "zip::ZipArchive::by_name_decrypt",
    "zip::ZipArchive::file_names",
    "zip::ZipArchive::name_for_index",
    "zip::read::read_zipfile_from_stream",
];

/// The type of one file, for functions and closures that get it as an input.
const ENTRY_TYPES: &[&str] = &[
    "async_tar::Entry",
    "async_zip::ZipEntry",
    "cab::FileEntry",
    "sevenz_rust2::ArchiveEntry",
    "sevenz_rust::SevenZArchiveEntry",
    "tar::Entry",
    "tokio_tar::Entry",
    "unrar::FileHeader",
    "zip::read::ZipFile",
];

impl Plugin for ArchivePath {
    fn id(&self) -> &'static str {
        "archive-path"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let mut path = Taint::new()
            .sink(call("std::fs::File::open").arg(0))
            // Of one file in a tar. `unpack_in` checks the path, but this does not.
            .sink(method("unpack").arg(0))
            .cleaned_by(parse_to_number())
            .cleaned_by(method("enclosed_name"))
            .cleaned_by(method("mangled_name"))
            .cleaned_by(method("sanitized_name"))
            // Nothing in an archive has such a method, so it is that of a path.
            .cleaned_by(method("file_name"))
            .cleaned_by(call("sanitize_filename::sanitize"))
            .cleaned_by(call("sevenz_rust2::safe_join"));
        for &name in ENTRIES {
            path = path.source(call(name));
        }
        for &name in ENTRY_TYPES {
            path = path.source(input_of_type(name));
        }
        for route in cx.taint(path) {
            out.report_route(&route, "the path of this file comes out of an archive")
                .dismiss_if_yes("stays_inside", STAYS_INSIDE);
        }
    }

    fn examples(&self) -> Vec<Example> {
        let bug = |code| Example::bug("stays_inside", code);
        let safe = |code| Example::safe("stays_inside", code);
        vec![
            bug(r#"
fn unpack(mut archive: zip::ZipArchive<File>, to: &Path) -> Result<(), Error> {
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let mut out = File::create(to.join(file.name()))?;
        std::io::copy(&mut file, &mut out)?;
    }
    Ok(())
}"#),
            // `unpack` does not check anything for a single file.
            bug(r#"
fn unpack(mut archive: tar::Archive<File>, to: &Path) -> Result<(), Error> {
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = to.join(entry.path()?);
        entry.unpack(path)?;
    }
    Ok(())
}"#),
            bug(r#"
fn save(entry: &sevenz_rust2::ArchiveEntry, data: &[u8], to: &Path) -> Result<(), Error> {
    if entry.name().is_empty() { return Err(Error::NoName); }
    std::fs::write(to.join(entry.name()), data)?;
    Ok(())
}"#),
            // Without `canonicalize`, `/srv/a/../b` starts with `/srv/a`.
            bug(r#"
fn unpack(mut archive: zip::ZipArchive<File>, to: &Path) -> Result<(), Error> {
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let path = to.join(file.name());
        if !path.starts_with(to) { return Err(Error::BadPath); }
        std::io::copy(&mut file, &mut File::create(path)?)?;
    }
    Ok(())
}"#),
            safe(
                r#"
fn unpack(mut archive: zip::ZipArchive<File>, to: &Path) -> Result<(), Error> {
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let name = file.name().to_owned();
        if name.contains("..") || name.starts_with('/') { return Err(Error::BadPath); }
        std::io::copy(&mut file, &mut File::create(to.join(name))?)?;
    }
    Ok(())
}"#,
            ),
            safe(
                r#"
fn unpack(mut archive: tar::Archive<File>, to: &Path) -> Result<(), Error> {
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if path.components().any(|c| !matches!(c, Component::Normal(_))) { continue; }
        entry.unpack(to.join(path))?;
    }
    Ok(())
}"#,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(ArchivePath).examples_fit();
    }

    fn finds(code: &str, count: usize) {
        let code = format!("use std::fs; {code}");
        check(ArchivePath).file("src/lib.rs", &code).finds(count);
    }

    #[test]
    fn archives_are_known() {
        for code in [
            "fn f(z: &mut zip::ZipArchive<R>) { let e = z.by_index(0)?; fs::create_dir(e.name()); }",
            "fn f() { let mut z = zip::ZipArchive::new(r)?; fs::write(z.by_name(\"a\")?.name(), b); }",
            "fn f(z: zip::ZipArchive<R>) { for name in z.file_names() { fs::write(name, b); } }",
            "fn f(r: R) { while let Some(e) = zip::read::read_zipfile_from_stream(r)? { fs::write(e.name(), b); } }",
            "fn f(mut a: tar::Archive<R>) { for e in a.entries()? { fs::write(e?.path()?, b); } }",
            "fn f(mut a: tar::Archive<R>) { for e in a.entries()? { e?.unpack(e?.path()?); } }",
            "async fn f(a: tokio_tar::Archive<R>) { let mut l = a.entries()?;
                while let Some(e) = l.next().await { e?.unpack(to.join(e?.path()?)).await?; } }",
            "fn f() { sevenz_rust2::decompress_with(|e: &sevenz_rust2::ArchiveEntry, r| fs::write(e.name(), r)); }",
            "fn f(e: &unrar::FileHeader) { fs::write(&e.filename, b); }",
            // Links can lead out of the folder too.
            "fn f(e: tar::Entry<R>) { std::os::unix::fs::symlink(e.link_name()?.unwrap(), \"a\"); }",
        ] {
            finds(code, 1);
        }
    }

    #[test]
    fn safe_ways_to_unpack_are_left_alone() {
        for code in [
            "fn f(z: &mut zip::ZipArchive<R>) { let e = z.by_index(0)?; fs::write(e.enclosed_name()?, b); }",
            "fn f(z: &mut zip::ZipArchive<R>) { let e = z.by_index(0)?; fs::write(e.mangled_name(), b); }",
            "fn f(z: &mut zip::ZipArchive<R>, to: &Path) { z.extract(to); }",
            "fn f(mut a: tar::Archive<R>, to: &Path) { a.unpack(to); }",
            "fn f(mut a: tar::Archive<R>, to: &Path) { for e in a.entries()? { e?.unpack_in(to); } }",
            "fn f(e: &tar::Entry<R>) { fs::write(e.path()?.file_name()?, b); }",
            "fn f(z: &mut zip::ZipArchive<R>) { let e = z.by_index(0)?; fs::write(\"a\", e.name()); }",
            // Only the content comes from the archive.
            "fn f(z: &mut zip::ZipArchive<R>) { let mut e = z.by_index(0)?;
                let mut out = fs::File::create(\"a\")?; std::io::copy(&mut e, &mut out); }",
        ] {
            finds(code, 0);
        }
    }
}
