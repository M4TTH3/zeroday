use zeroday_sdk::{
    Example, Findings, Plugin, ProjectCx, Taint, call, parse_to_number, web_request_params,
};

/// Reports a file or folder with a path from a request. With a name such as
/// `../../etc/passwd`, the visitor can read or change any file.
///
/// To fix it, only use the last part with `Path::file_name`, or resolve the path
/// with `canonicalize` and check that it is still in the right folder.
pub struct PathTraversal;

const STAYS_INSIDE: &str = "Is one of these true for the file in `matched`: the code stops for a \
                            path with `..` in it, it stops for a name with a slash in it or \
                            replaces the slash, it only keeps harmless letters or the last part of \
                            the path, it only takes names from a list or a folder, it uses a hash \
                            or another code of the name, or it compares the start of the path with \
                            the intended folder after `canonicalize`? A check of only the ending, \
                            of another variable, after the file is used, or one that only writes a \
                            log line does not count.";

impl Plugin for PathTraversal {
    fn id(&self) -> &'static str {
        "path-traversal"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let path = Taint::new()
            .source(web_request_params())
            // All that read a file, and all that change one.
            .sink(call("std::fs::File::open").arg(0))
            .sink(call("std::fs::File::create").arg(0))
            .cleaned_by(parse_to_number())
            // Only that of `Path`. An uploaded file also has a `file_name`, but
            // the visitor chose that one.
            .cleaned_by(call("std::path::Path::file_name"))
            .cleaned_by(call("std::path::PathBuf::file_name"))
            // There is never a `/` in it.
            .cleaned_by(call("std::path::Path::extension"))
            .cleaned_by(call("std::path::PathBuf::extension"))
            .cleaned_by(call("sanitize_filename::sanitize"))
            // Without a dot, there is no `..`.
            .safe_letters("-_");
        for route in cx.taint(path.names_so_far_are_from_libraries()) {
            out.report_route(&route, "the path of this file comes from a request")
                .dismiss_if_yes("stays_inside", STAYS_INSIDE);
        }
    }

    fn examples(&self) -> Vec<Example> {
        let bug = |code| Example::bug("stays_inside", code);
        let safe = |code| Example::safe("stays_inside", code);
        vec![
            bug(r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let path = Path::new("/srv/files").join(&p.file);
    File::open(path)
}"#),
            bug(r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if p.file.is_empty() { return Err(Error::BadPath); }
    let path = format!("/srv/files/{}", p.file);
    File::open(path)
}"#),
            bug(r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if !p.file.ends_with(".pdf") { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(&p.file);
    File::open(path)
}"#),
            // It resolves the path, but does not check it.
            bug(r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let full = Path::new(ROOT).join(&p.file).canonicalize()?;
    info!("serving {}", full.display());
    File::open(full)
}"#),
            // `/srv/files/../secret` starts the same.
            bug(r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let path = Path::new("/srv/files").join(&p.file);
    if !path.starts_with("/srv/files") { return Err(Error::BadPath); }
    File::open(path)
}"#),
            // Only one of the two is checked.
            bug(r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if p.user.contains("..") { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(&p.user).join(&p.file);
    File::open(path)
}"#),
            // `....//` becomes `../`.
            bug(r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let name = p.file.replace("../", "");
    File::open(format!("/srv/files/{name}"))
}"#),
            bug(r#"
async fn upload(mut form: Multipart) -> Result<(), Error> {
    while let Some(field) = form.next_field().await? {
        let name = field.file_name().unwrap_or("upload").to_string();
        let data = field.bytes().await?;
        tokio::fs::write(format!("uploads/{name}"), data).await?;
    }
    Ok(())
}"#),
            bug(r#"
async fn remove(Path(name): Path<String>) -> Result<(), Error> {
    let path = in_uploads(&name);
    tokio::fs::remove_file(path).await?;
    Ok(())
}
fn in_uploads(name: &str) -> PathBuf {
    PathBuf::from("uploads").join(name)
}"#),
            bug(r#"
async fn page(Path(slug): Path<String>) -> Result<Html<String>, Error> {
    Ok(Html(load(&slug)?))
}
fn load(slug: &str) -> Result<String, Error> {
    let path = format!("pages/{slug}.html");
    if !Path::new(&path).exists() { return Err(Error::NotFound); }
    Ok(std::fs::read_to_string(path)?)
}"#),
            safe(
                r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    if p.file.contains("..") || p.file.starts_with('/') { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(&p.file);
    File::open(path)
}"#,
            ),
            safe(
                r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let full = Path::new(ROOT).join(&p.file).canonicalize()?;
    if !full.starts_with(ROOT) { return Err(Error::BadPath); }
    File::open(full)
}"#,
            ),
            safe(
                r#"
fn get(Query(p): Query<Params>) -> Result<File, Error> {
    let rel = Path::new(&p.file);
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) { return Err(Error::BadPath); }
    let path = Path::new("/srv/files").join(rel);
    File::open(path)
}"#,
            ),
            safe(
                r#"
async fn page(Path(slug): Path<String>) -> Result<String, Error> {
    if slug.contains(['/', '\\']) { return Err(Error::NotFound); }
    load(&slug)
}
fn load(slug: &str) -> Result<String, Error> {
    Ok(std::fs::read_to_string(format!("pages/{slug}.html"))?)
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
        check(PathTraversal).examples_fit();
    }

    #[test]
    fn a_file_name_has_no_folders() {
        let code = r#"
            use std::path::Path;
            fn f(Query(p): Query<Params>) {
                let name = Path::new(&p.file).file_name().unwrap();
                std::fs::read(Path::new("files").join(name));
            }"#;
        check(PathTraversal).file("src/lib.rs", code).finds(0);
    }

    #[test]
    fn a_sanitized_name_is_safe() {
        for (clean, count) in [
            ("sanitize_filename::sanitize(&p.file)", 0),
            // Its options can turn off what we need.
            ("sanitize_filename::sanitize_with_options(&p.file, o)", 1),
            ("sanitize(&p.file)", 1),
        ] {
            let code = format!("fn f(Query(p): Query<Params>) {{ std::fs::read({clean}); }}");
            check(PathTraversal).file("src/lib.rs", &code).finds(count);
        }
    }

    #[test]
    fn only_the_end_of_a_name_is_safe() {
        for (part, count) in [
            ("Path::new(&p.file).extension()", 0),
            ("PathBuf::from(&p.file).extension()", 0),
            // For `...` that is `..`.
            ("Path::new(&p.file).file_stem()", 1),
            ("p.file.extension()", 1),
        ] {
            let code = format!(
                "use std::path::{{Path, PathBuf}};
                fn f(Query(p): Query<Params>) {{ std::fs::read(format!(\"a.{{}}\", {part})); }}"
            );
            check(PathTraversal).file("src/lib.rs", &code).finds(count);
        }
    }

    #[test]
    fn links_count_too() {
        let code = "use std::os::unix::fs::symlink;
        fn f(Query(p): Query<Params>) { symlink(&p.to, \"a\"); symlink(\"a\", &p.from); }";
        check(PathTraversal).file("src/lib.rs", code).finds(2);
        let code = "use std::os::windows::fs::{symlink_dir, symlink_file};
        fn f(Query(p): Query<Params>) { symlink_dir(&p.to, \"a\"); symlink_file(\"a\", &p.from); }";
        check(PathTraversal).file("src/lib.rs", code).finds(2);
    }

    #[test]
    fn both_paths_of_a_copy_count() {
        let code = "fn f(Query(p): Query<Params>) {
            std::fs::copy(&p.from, \"a\");
            std::fs::copy(\"a\", &p.to);
        }";
        check(PathTraversal).file("src/lib.rs", code).finds(2);
    }
}
