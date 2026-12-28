//! Finds the Rust packages in a project, to know what `crate` means in a file.

use zeroday_ast::Package;

/// Reads every `Cargo.toml`. `read` gives the text of a file.
pub fn find<'a>(
    paths: impl Iterator<Item = &'a String>,
    read: impl Fn(&str) -> Option<String>,
) -> Vec<Package> {
    paths
        .filter_map(|path| {
            let folder = path.strip_suffix("Cargo.toml")?;
            if !folder.is_empty() && !folder.ends_with('/') {
                return None;
            }
            Some(Package {
                folder: folder.trim_end_matches('/').to_owned(),
                name: name(&read(path)?)?,
            })
        })
        .collect()
}

/// The name code uses for a package. `my-app` is `my_app` in code.
fn name(manifest: &str) -> Option<String> {
    let manifest: toml::Table = manifest.parse().ok()?;
    let name = |table: &str| manifest.get(table)?.get("name")?.as_str();
    let name = name("lib").or(name("package"))?;
    Some(name.replace('-', "_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_have_a_folder_and_a_name() {
        let paths = [
            "Cargo.toml",
            "a/Cargo.toml",
            "b/Cargo.toml",
            "my-Cargo.toml",
        ];
        let paths: Vec<String> = paths.map(str::to_owned).to_vec();
        let found = find(paths.iter(), |path| {
            let text = match path {
                "Cargo.toml" => "[workspace]",
                "a/Cargo.toml" => "[package]\nname = \"my-app\"",
                "b/Cargo.toml" => "[package]\nname = \"b\"\n[lib]\nname = \"core_b\"",
                _ => "[package]\nname = \"no\"",
            };
            Some(text.to_owned())
        });
        let found: Vec<_> = found.iter().map(|p| (&*p.folder, &*p.name)).collect();
        assert_eq!(found, [("a", "my_app"), ("b", "core_b")]);
    }
}
