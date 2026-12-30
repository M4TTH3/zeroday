use zeroday_sdk::{
    Example, Findings, Plugin, ProjectCx, Taint, call, input_of_type, method, parse_to_number,
};

/// Reports a file or folder that is written, moved or deleted, if its path comes out of a
/// zip, tar, 7z, rar or cab file. A file in there can be called `../../.bashrc`, and then it
/// ends up outside the folder that you unpack to.
///
/// To fix it, unpack everything at once with `unpack` or `extract`, or one file of a tar
/// with `unpack_in`. For a zip there is also `enclosed_name`, but that only looks at the
/// name. If an earlier file is a link to another folder, the path still goes through it.
pub struct ArchivePath;

const STAYS_INSIDE: &str = "Does the code before `matched` make sure that the file cannot be \
                            outside the intended folder? Each of these is enough: it stops for a \
                            name with `..` or skips it, it only uses the last part or the normal \
                            parts of the name, the name comes from `enclosed_name` or a function \
                            like it, it is a hash or another code of the name, or the start of the \
                            path is compared with the folder after `canonicalize`. Without \
                            `canonicalize`, `starts_with` is not enough, and neither is a log line \
                            or `debug_assert!`. If `matched` can create a link, such as `unpack` \
                            or `symlink`, links must be skipped or the place where they lead must \
                            be checked, or the answer is no.";

/// What is in an unpacked file also comes out of the archive.
const READS: &[&str] = &[
    "async_std::fs::File::open",
    "async_std::fs::read",
    "async_std::fs::read_to_string",
    "fs_err::File::open",
    "fs_err::read",
    "fs_err::read_to_string",
    "fs_err::tokio::File::open",
    "fs_err::tokio::read",
    "fs_err::tokio::read_to_string",
    "std::fs::File::open",
    "std::fs::read",
    "std::fs::read_to_string",
    "tokio::fs::File::open",
    "tokio::fs::read",
    "tokio::fs::read_to_string",
];

/// What gives the files in an archive.
const ENTRIES: &[&str] = &[
    // Without a package, it can be of any, also your own.
    "ArchiveEntry::name",
    "SevenZArchiveEntry::name",
    "ZipArchive::by_index",
    "ZipArchive::by_index_data",
    "ZipArchive::by_index_decrypt",
    "ZipArchive::by_index_raw",
    "ZipArchive::by_index_seek",
    "ZipArchive::by_index_with_options",
    "ZipArchive::by_name",
    "ZipArchive::by_name_decrypt",
    "ZipArchive::by_name_seek",
    "ZipArchive::by_path",
    "ZipArchive::by_path_decrypt",
    "ZipArchive::file_names",
    "ZipArchive::name_for_index",
    "ZipFileReader::new",
    "ZipFileReader::with_tokio",
    "async_tar::Archive::entries",
    "async_tar::Archive::entries_raw",
    "cab::Cabinet::new",
    "sevenz_rust2::Archive::open",
    "sevenz_rust2::Archive::open_with_password",
    "sevenz_rust2::Archive::read",
    "sevenz_rust2::ArchiveReader::new",
    "sevenz_rust2::ArchiveReader::open",
    "sevenz_rust2::decompress_file_with_extract_fn",
    "sevenz_rust2::decompress_with_extract_fn",
    "sevenz_rust2::decompress_with_extract_fn_and_password",
    "sevenz_rust::Archive::open",
    "sevenz_rust::Archive::read",
    "sevenz_rust::SevenZReader::new",
    "sevenz_rust::SevenZReader::open",
    "sevenz_rust::decompress_file_with_extract_fn",
    "sevenz_rust::decompress_with_extract_fn",
    "sevenz_rust::decompress_with_extract_fn_and_password",
    "tar::Archive::entries",
    "tar::Archive::entries_with_seek",
    "tokio_tar::Archive::entries",
    "tokio_tar::Archive::entries_raw",
    "unrar::Archive::new",
    "unrar::Archive::with_password",
    "zip::read::read_zipfile_from_stream",
    "zip::read::read_zipfile_from_stream_with_compressed_size",
    "zip::read::read_zipfile_from_stream_with_options",
];

/// The types of one file, or of an archive that only gives names and files. For
/// functions and closures that get one as an input.
const ENTRY_TYPES: &[&str] = &[
    "async_tar::Entry",
    "async_zip::ZipEntry",
    "cab::Cabinet",
    "cab::FileEntry",
    "sevenz_rust2::Archive",
    "sevenz_rust2::ArchiveEntry",
    "sevenz_rust2::ArchiveReader",
    "sevenz_rust::Archive",
    "sevenz_rust::SevenZArchiveEntry",
    "sevenz_rust::SevenZReader",
    "tar::Entry",
    "tokio_tar::Entry",
    "unrar::FileHeader",
    "unrar::OpenArchive",
    "zip::read::ZipFile",
];

impl Plugin for ArchivePath {
    fn id(&self) -> &'static str {
        "archive-path"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let mut path = Taint::new()
            // Everything that writes, moves or deletes. If a program only reads a file with
            // such a name, that does little harm.
            .sink(call("std::fs::File::create").arg(0))
            // Of one file in a tar. `unpack_in` checks the path, but this does not.
            .sink(method("unpack").arg(0))
            .cleaned_by(parse_to_number())
            .cleaned_by(method("enclosed_name"))
            .cleaned_by(method("mangled_name"))
            .cleaned_by(method("sanitized_name"))
            // Those of a path. Files in an archive have no such methods.
            .cleaned_by(method("extension"))
            .cleaned_by(method("file_name"))
            .cleaned_by(call("sanitize_filename::sanitize"))
            .safe_letters("-_");
        for &name in ENTRIES {
            path = path.source(call(name));
        }
        for &name in ENTRY_TYPES {
            path = path.source(input_of_type(name));
        }
        for &name in READS {
            path = path.only_passes(call(name).arg(0));
        }
        for route in cx.taint(path.names_so_far_are_from_libraries()) {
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
            // A first file can be a link to another folder, and the next one goes through it.
            bug(r#"
fn unpack(mut archive: tar::Archive<File>, to: &Path) -> Result<(), Error> {
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if path.components().any(|c| !matches!(c, Component::Normal(_))) { continue; }
        entry.unpack(to.join(path))?;
    }
    Ok(())
}"#),
            bug(r#"
fn link(entry: &tar::Entry<File>, to: &Path) -> Result<(), Error> {
    let name = entry.path()?.into_owned();
    if name.components().any(|c| !matches!(c, Component::Normal(_))) { return Err(Error::BadPath); }
    let Some(target) = entry.link_name()? else { return Ok(()) };
    std::os::unix::fs::symlink(target, to.join(name))?;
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
        std::io::copy(&mut entry, &mut File::create(to.join(path))?)?;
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
    fn an_unpacked_file_is_from_the_archive() {
        let code = |read: &str| {
            format!(
                "fn f(e: zip::read::ZipFile<'_, R>) {{ let text = {read}?; fs::write(text.line(), b); }}"
            )
        };
        finds(&code("fs::read_to_string(to.join(e.name()))"), 1);
        finds(&code("read(fs::File::open(to.join(e.name()))?)"), 1);
        finds(
            &code("async_std::fs::read_to_string(to.join(e.name())).await"),
            1,
        );
        finds(&code("fs::read_to_string(to)"), 0);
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
            "use zip::read::ZipArchive; fn f(mut z: ZipArchive<R>) { fs::write(z.by_index(0)?.name(), b); }",
            "fn f(z: S) { let mut z = zip::ZipArchive::new(z)?; fs::write(z.by_index_decrypt(0, p)?.name(), b); }",
            "fn f(e: zip::read::ZipFile<'_, R>) { fs::write(to.join(e.name()), b); }",
            "struct S { z: zip::ZipArchive<R> } impl S { fn zip(&mut self) -> &mut zip::ZipArchive<R> { &mut self.z } }
                fn f(s: &mut S) { let e = s.zip().by_index(0)?; fs::write(e.name(), b); }",
            "fn f(r: R) { sevenz_rust2::decompress_with_extract_fn(r, \"out\", |e, r, to| { fs::write(e.name(), b); Ok(true) }); }",
            "fn f(r: R) { sevenz_rust2::decompress_with_extract_fn(r, \"out\", save); }
                fn save(e: &E, r: &mut dyn Read, to: &PathBuf) -> bool { fs::write(e.name(), b); true }",
            "fn f(e: &sevenz_rust2::ArchiveEntry) { fs::write(e.name(), b); }",
            "fn f() { let a = sevenz_rust2::Archive::open(\"a.7z\")?; for e in &a.files { fs::write(e.name(), b); } }",
            "fn f() { let mut a = unrar::Archive::new(\"a.rar\").open_for_processing()?;
                while let Some(h) = a.read_header()? { fs::write(&h.entry().filename, b); a = h.skip()?; } }",
            "fn f(r: R) { let c = cab::Cabinet::new(r)?; for d in c.folder_entries() { for e in d.file_entries() {
                fs::write(e.name(), b); } } }",
            // As in a library, where nobody opens it here.
            "fn f(c: &mut cab::Cabinet<R>) { for d in c.folder_entries() { for e in d.file_entries() {
                fs::write(e.name(), b); } } }",
            "fn f(mut z: sevenz_rust2::ArchiveReader<R>) { z.for_each_entries(|e, r| { fs::write(e.name(), b); }); }",
            "fn f(r: R) { each(r, |e, r, to| { fs::write(e.name(), b); }); }
                fn each(r: R, save: impl FnMut(&E, &mut dyn Read, &PathBuf) -> bool) { sevenz_rust2::decompress_with_extract_fn(r, \"out\", save); }",
            "fn f(r: R) { each(r, |e, path| { fs::write(path, b); }); }
                fn each(r: R, run: impl Fn(&mut tar::Entry<R>, PathBuf)) {
                    for e in tar::Archive::new(r).entries()? { let mut e = e?; let path = e.path()?.into_owned(); run(&mut e, path); } }",
            "async fn f() { let z = async_zip::tokio::read::fs::ZipFileReader::new(\"a.zip\").await?;
                for e in z.file().entries() { fs::write(e.filename().as_str()?, b); } }",
            "fn f(r: R) { let mut z = sevenz_rust2::ArchiveReader::new(r, p)?;
                z.for_each_entries(|e, r| { fs::write(to.join(e.name()), b); }); }",
            "fn f(e: &unrar::FileHeader) { fs::write(&e.filename, b); }",
            // Links can lead out of the folder too.
            "fn f(e: tar::Entry<R>) { std::os::unix::fs::symlink(e.link_name()?.unwrap(), \"a\"); }",
        ] {
            finds(code, 1);
        }
    }

    /// Anybody can add a method with the name of one that cleans.
    #[test]
    fn your_own_file_name_can_give_the_whole_path() {
        let named = "trait Named { fn file_name(&self) -> String; }
            impl Named for zip::read::ZipFile<'_> { fn file_name(&self) -> String { self.name().to_owned() } }";
        let unpack = "fn f(z: &mut zip::ZipArchive<R>) { let e = z.by_index(0)?; fs::write(e.file_name(), b); }";
        finds(&format!("{named} {unpack}"), 1);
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
            "fn f(e: &tar::Entry<R>) { fs::write(format!(\"a.{}\", e.path()?.extension()?), b); }",
            "fn f(e: &tar::Entry<R>) { fs::write(sanitize_filename::sanitize(e.path()?), b); }",
            "fn f(e: &tar::Entry<R>) { let n: u32 = e.path()?.parse()?; fs::write(format!(\"{n}\"), b); }",
            "fn f(z: &mut zip::ZipArchive<R>) { let e = z.by_index(0)?; fs::write(e.sanitized_name(), b); }",
            // What a function gives back is no file of an archive.
            "fn f(count: impl Fn(&tar::Entry<R>) -> String) { fs::write(count(x), b); }",
            "fn f(z: &mut zip::ZipArchive<R>) { let e = z.by_index(0)?; fs::write(\"a\", e.name()); }",
            // Only the content comes from the archive.
            "fn f(z: &mut zip::ZipArchive<R>) { let mut e = z.by_index(0)?;
                let mut out = fs::File::create(\"a\")?; std::io::copy(&mut e, &mut out); }",
        ] {
            finds(code, 0);
        }
    }
}
