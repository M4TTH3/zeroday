//! Finds the Rust packages in a project, to know what `crate` and the names of
//! other packages mean in a file.

use std::collections::{BTreeSet, HashMap, HashSet};

use toml::{Table, Value};
use zeroday_ast::{Package, Written, clean_path};

use crate::problem::Problem;

/// The packages of a project, and what is wrong with them.
#[derive(Default)]
pub struct Found {
    pub packages: Vec<Package>,
    pub problems: Vec<Problem>,
}

/// Reads every `Cargo.toml`. `read` gives the text of a file.
pub fn find<'a>(
    paths: impl Iterator<Item = &'a String>,
    read: impl Fn(&str) -> Option<String>,
) -> Found {
    let mut found = Found::default();
    let mut manifests = Vec::new();
    for path in paths {
        let Some(folder) = path.strip_suffix("Cargo.toml") else {
            continue;
        };
        if !folder.is_empty() && !folder.ends_with('/') {
            continue;
        }
        let Some(text) = read(path) else {
            continue;
        };
        match text.parse() {
            Ok(table) => manifests.push(Manifest {
                folder: folder.trim_end_matches('/').to_owned(),
                table,
            }),
            Err(_) => found.problems.push(Problem {
                path: path.clone(),
                what: "is not valid, so names in this package can be wrong".to_owned(),
            }),
        }
    }
    // The package at the top gets its own name first.
    manifests.sort_by_cached_key(|one| (one.folder.len(), one.folder.clone()));
    let all = Manifests::of(&manifests);
    for manifest in &manifests {
        found.problems.extend(manifest.problems());
        found.packages.extend(all.package(manifest));
    }
    found
}

/// A `Cargo.toml`.
struct Manifest {
    folder: String,
    table: Table,
}

/// Parts of a package that can have files of their own, and what the modules in
/// them start with.
const TARGETS: [(&str, &str); 4] = [
    ("bin", "bin"),
    ("test", "tests"),
    ("bench", "benches"),
    ("example", "examples"),
];

impl Manifest {
    /// What code calls this package. `my-app` is `my_app` in code.
    fn name(&self) -> Option<String> {
        let name = |table: &str| self.table.get(table)?.get("name")?.as_str();
        // Without `[package]` it only lists other packages.
        self.table.get("package")?;
        Some(in_code(name("lib").or(name("package"))?))
    }

    /// What it is called in the `Cargo.toml` of others, written as in code.
    fn published_as(&self) -> Option<String> {
        Some(in_code(self.table.get("package")?.get("name")?.as_str()?))
    }

    /// Files where a program or library starts, with the name of each.
    fn starts(&self) -> Vec<(String, String)> {
        let text = |table: &Value, key: &str| Some(table.get(key)?.as_str()?.to_owned());
        let mut starts = Vec::new();
        if let Some(path) = self.table.get("lib").and_then(|lib| text(lib, "path")) {
            starts.push((path, String::new()));
        }
        if let Some(path) = self.table.get("package").and_then(|own| text(own, "build")) {
            starts.push((path, "build".to_owned()));
        }
        for (key, folder) in TARGETS {
            let targets = self.table.get(key).and_then(Value::as_array);
            for target in targets.into_iter().flatten() {
                let Some(name) = text(target, "name") else {
                    continue;
                };
                let paths = match text(target, "path") {
                    Some(path) => vec![path],
                    // Otherwise cargo finds it anyway.
                    None if self.lists_all(key) => self.usual_paths(folder, &name),
                    None => Vec::new(),
                };
                let full_name = format!("{folder}::{}", in_code(&name));
                starts.extend(paths.into_iter().map(|path| (path, full_name.clone())));
            }
        }
        starts
    }

    /// Whether only what the `Cargo.toml` lists counts, as with `autotests = false`.
    fn lists_all(&self, target: &str) -> bool {
        let key = match target {
            "bench" => "autobenches".to_owned(),
            _ => format!("auto{target}s"),
        };
        let line = self.table.get("package").and_then(|own| own.get(key));
        line.and_then(Value::as_bool) == Some(false)
    }

    /// Where cargo looks for a program with this name.
    fn usual_paths(&self, folder: &str, name: &str) -> Vec<String> {
        let folder = match folder {
            "bin" => "src/bin",
            other => other,
        };
        let mut paths = vec![
            format!("{folder}/{name}.rs"),
            format!("{folder}/{name}/main.rs"),
        ];
        let package = self.table.get("package").and_then(|own| own.get("name"));
        if folder == "src/bin" && package.and_then(Value::as_str) == Some(name) {
            paths.push("src/main.rs".to_owned());
        }
        paths
    }

    fn problems(&self) -> Vec<Problem> {
        let starts = self.starts().into_iter();
        let odd = starts.filter(|(path, _)| !path.ends_with(".rs"));
        odd.map(|(path, _)| Problem {
            path: match self.folder.is_empty() {
                true => "Cargo.toml".to_owned(),
                false => format!("{}/Cargo.toml", self.folder),
            },
            what: format!("uses {path}, which is not a .rs file, so it was not scanned"),
        })
        .collect()
    }

    /// Everything this package depends on. Later ones replace earlier ones.
    fn dependencies(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.dependencies_in(&["dev-dependencies", "build-dependencies", "dependencies"])
    }

    /// The same, but only for some tables.
    fn dependencies_in(
        &self,
        kinds: &'static [&'static str],
    ) -> impl Iterator<Item = (&String, &Value)> + use<'_> {
        let targets = self.table.get("target").and_then(Value::as_table);
        kinds.iter().copied().flat_map(move |kind| {
            let targets = targets.into_iter().flat_map(Table::values);
            let special = targets.filter_map(move |target| target.get(kind));
            let all = special.chain(self.table.get(kind));
            all.filter_map(Value::as_table).flatten()
        })
    }

    /// What rules can ask about it.
    fn written(&self) -> Option<Written> {
        let sorted = |names: BTreeSet<String>| names.into_iter().collect();
        let needed = |kind| {
            let all = self.dependencies_in(kind);
            sorted(all.map(|(key, _)| in_code(key)).collect())
        };
        Some(Written {
            name: self.table.get("package")?.get("name")?.as_str()?.to_owned(),
            features: sorted(self.features()),
            dependencies: needed(&["dependencies"]),
            dev_dependencies: needed(&["dev-dependencies"]),
            build_dependencies: needed(&["build-dependencies"]),
        })
    }

    /// An optional dependency is a feature too, if no other one has a `dep:` for it.
    fn features(&self) -> BTreeSet<String> {
        let features = self.table.get("features").and_then(Value::as_table);
        let needs = features.into_iter().flat_map(Table::values);
        let needs = needs.filter_map(Value::as_array).flatten();
        let hidden = needs.filter_map(|need| need.as_str()?.strip_prefix("dep:"));
        let hidden: HashSet<&str> = hidden.collect();
        let optional = self.dependencies_in(&["build-dependencies", "dependencies"]);
        let optional = optional.filter(|(key, value)| {
            let is_optional = value.get("optional").and_then(Value::as_bool);
            is_optional == Some(true) && !hidden.contains(key.as_str())
        });
        let names = features.into_iter().flat_map(Table::keys);
        names.chain(optional.map(|(key, _)| key)).cloned().collect()
    }

    /// The packages that this one puts in place of others, as in
    /// `[patch.crates-io] serde = { path = "tests/serde" }`.
    fn replaced(&self) -> impl Iterator<Item = (&String, &Value)> {
        let patches = self.table.get("patch").and_then(Value::as_table);
        let patches = patches.into_iter().flat_map(Table::values);
        let all = patches.chain(self.table.get("replace"));
        all.filter_map(Value::as_table).flatten()
    }
}

/// All packages, with what they call each other.
struct Manifests<'a> {
    all: &'a [Manifest],
    /// The full name of the package in each folder.
    names: HashMap<&'a str, String>,
    /// The folders of packages with real code. That is also one in `tests`, if real code
    /// needs it.
    real: HashSet<String>,
}

/// Where a dependency leads.
enum Source {
    /// A folder of the project.
    Folder(String),
    /// A package from somewhere else.
    Outside(String),
    /// The workspace that says so is not where we look for it.
    Unknown,
}

impl<'a> Manifests<'a> {
    fn of(all: &'a [Manifest]) -> Self {
        let mut manifests = Manifests {
            all,
            names: HashMap::new(),
            real: HashSet::new(),
        };
        // A package here can have the same name as one from somewhere else. They
        // are not the same, so ours gets another name.
        let mut taken: HashSet<String> = ["std", "core", "alloc", "proc_macro", "test"]
            .map(str::to_owned)
            .into();
        for manifest in all {
            for (key, value) in manifest.dependencies() {
                if let Source::Outside(name) = manifests.source(manifest, key, value) {
                    taken.insert(name);
                }
            }
        }
        for manifest in all {
            let Some(name) = manifest.name() else {
                continue;
            };
            let name = match (taken.insert(name.clone()), &*manifest.folder) {
                (true, _) => name,
                (false, "") => format!("./{name}"),
                (false, folder) => format!("{folder}/{name}"),
            };
            manifests.names.insert(&manifest.folder, name);
        }
        manifests.real = manifests.real();
        manifests
    }

    fn real(&self) -> HashSet<String> {
        /// With `fuzz`, which `cargo fuzz` makes.
        const TEST_FOLDERS: [&str; 4] = ["tests", "benches", "examples", "fuzz"];

        let is_test = |folder: &str| folder.split('/').any(|part| TEST_FOLDERS.contains(&part));
        let by_folder: HashMap<&str, &Manifest> =
            self.all.iter().map(|one| (&*one.folder, one)).collect();
        // One without a name only lists others.
        let packages = self
            .all
            .iter()
            .filter(|one| self.names.contains_key(&*one.folder));
        let folders = packages.map(|one| one.folder.clone());
        let mut todo: Vec<String> = folders.clone().filter(|folder| !is_test(folder)).collect();
        // If there is nothing else, these are what the project is about.
        if todo.is_empty() {
            todo = folders.collect();
        }
        let mut real = HashSet::new();
        while let Some(folder) = todo.pop() {
            if !real.insert(folder.clone()) {
                continue;
            }
            let Some(manifest) = by_folder.get(&*folder) else {
                continue;
            };
            let needed = manifest.dependencies_in(&["build-dependencies", "dependencies"]);
            let needed = needed.chain(manifest.replaced());
            todo.extend(needed.filter_map(
                |(key, value)| match self.source(manifest, key, value) {
                    Source::Folder(folder) if !real.contains(&folder) => Some(folder),
                    _ => None,
                },
            ));
        }
        real
    }

    fn package(&self, manifest: &Manifest) -> Option<Package> {
        let name = self.names.get(manifest.folder.as_str())?.clone();
        let mut others = HashMap::new();
        let mut dependencies = HashSet::new();
        let mut needs_unknown = false;
        let own = manifest.name()?;
        if own != name {
            others.insert(own, name.clone());
        }
        for (key, value) in manifest.dependencies() {
            let target = match self.source(manifest, key, value) {
                Source::Folder(folder) => self.names.get(folder.as_str()).cloned(),
                Source::Outside(name) => Some(name),
                Source::Unknown => None,
            };
            needs_unknown |= target.is_none();
            let key = in_code(key);
            dependencies.insert(key.clone());
            match target {
                Some(target) if target != key => others.insert(key, target),
                _ => others.remove(&key),
            };
        }
        Some(Package {
            folder: manifest.folder.clone(),
            name,
            others,
            dependencies,
            published_as: manifest.published_as()?,
            needs_unknown,
            starts: manifest.starts(),
            only_listed: {
                let listed = TARGETS.iter().filter(|(key, _)| manifest.lists_all(key));
                listed.map(|&(_, folder)| folder).collect()
            },
            is_test: !self.real.contains(&manifest.folder),
            edition: self.edition(manifest),
            written: manifest.written()?,
        })
    }

    /// The edition of Rust. Without a line for it, that is the first one.
    fn edition(&self, manifest: &Manifest) -> Option<u16> {
        let Some(line) = manifest.table.get("package")?.get("edition") else {
            return Some(2015);
        };
        let shared = || {
            let workspace = self.workspace_of(manifest)?.table.get("workspace")?;
            workspace.get("package")?.get("edition")?.as_str()
        };
        line.as_str().or_else(shared)?.parse().ok()
    }

    /// Where a line such as `key = { path = "../a" }` leads.
    fn source(&self, manifest: &Manifest, key: &str, value: &Value) -> Source {
        let (mut manifest, mut value) = (manifest, value);
        if value.get("workspace").is_some() {
            match self.workspace_value(manifest, key) {
                Some(shared) => (manifest, value) = shared,
                None => return Source::Unknown,
            }
        }
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        if let Some(path) = text("path")
            && let Some(folder) = clean_path(&format!("{}/{path}", manifest.folder))
        {
            return Source::Folder(folder);
        }
        Source::Outside(in_code(text("package").unwrap_or(key)))
    }

    /// The closest `[workspace]` above.
    fn workspace_of(&self, manifest: &Manifest) -> Option<&'a Manifest> {
        let is_above = |other: &&Manifest| {
            let rest = manifest.folder.strip_prefix(other.folder.as_str());
            rest.is_some_and(|rest| {
                other.folder.is_empty() || matches!(rest.chars().next(), None | Some('/'))
            })
        };
        let mut above = self.all.iter().rev().filter(is_above);
        above.find(|other| other.table.contains_key("workspace"))
    }

    /// The same line in its `[workspace.dependencies]`.
    fn workspace_value(&self, manifest: &Manifest, key: &str) -> Option<(&'a Manifest, &'a Value)> {
        let workspace = self.workspace_of(manifest)?;
        let value = workspace
            .table
            .get("workspace")?
            .get("dependencies")?
            .get(key)?;
        Some((workspace, value))
    }
}

fn in_code(name: &str) -> String {
    name.replace('-', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(files: &[(&str, &str)]) -> Found {
        let paths: Vec<String> = files.iter().map(|(path, _)| (*path).to_owned()).collect();
        find(paths.iter(), |path| {
            let file = files.iter().find(|(own, _)| *own == path)?;
            Some(file.1.to_owned())
        })
    }

    #[test]
    fn every_package_has_an_edition() {
        let shared = "[workspace.package]\nedition = \"2021\"\n[workspace]\nmembers = [\"*\"]";
        for (line, expected) in [
            ("edition = \"2018\"", Some(2018)),
            ("edition.workspace = true", Some(2021)),
            ("edition = { workspace = true }", Some(2021)),
            // This is what cargo does.
            ("", Some(2015)),
            ("edition = \"next\"", None),
        ] {
            let package = format!("[package]\nname = \"a\"\n{line}");
            let found = found(&[("Cargo.toml", shared), ("a/Cargo.toml", &package)]);
            assert_eq!(found.packages[0].edition, expected, "{line}");
        }
    }

    #[test]
    fn packages_have_a_folder_and_a_name() {
        let found = found(&[
            ("Cargo.toml", "[workspace]"),
            ("a/Cargo.toml", "[package]\nname = \"my-app\""),
            (
                "b/Cargo.toml",
                "[package]\nname = \"b\"\n[lib]\nname = \"core_b\"",
            ),
            ("my-Cargo.toml", "[package]\nname = \"no\""),
        ]);
        let names = found.packages.iter().map(|p| (&*p.folder, &*p.name));
        assert_eq!(
            names.collect::<Vec<_>>(),
            [("a", "my_app"), ("b", "core_b")]
        );
    }

    #[test]
    fn a_package_can_be_only_for_tests() {
        let uses = |name: &str, kind: &str, path: &str| {
            format!("[package]\nname = \"{name}\"\n[{kind}]\nx = {{ path = \"{path}\" }}")
        };
        let app = uses("app", "dependencies", "tests/needed");
        let needed = uses("needed", "build-dependencies", "../needed_too");
        let server = uses("server", "dependencies", "../helper");
        let dev = uses("dev", "dev-dependencies", "tests/server");
        let found = found(&[
            ("Cargo.toml", &app),
            ("dev/Cargo.toml", &dev),
            ("tests/needed/Cargo.toml", &needed),
            (
                "tests/needed_too/Cargo.toml",
                "[package]\nname = \"needed-too\"",
            ),
            ("tests/server/Cargo.toml", &server),
            ("tests/helper/Cargo.toml", "[package]\nname = \"helper\""),
            ("fuzz/Cargo.toml", "[package]\nname = \"app-fuzz\""),
            ("latests/Cargo.toml", "[package]\nname = \"latests\""),
        ]);
        let tests = found.packages.iter().filter(|package| package.is_test);
        let mut tests: Vec<&str> = tests.map(|package| &*package.name).collect();
        tests.sort_unstable();
        assert_eq!(tests, ["app_fuzz", "helper", "server"]);
    }

    /// Each was once looked at again for every package that needs it.
    #[test]
    fn hundreds_of_packages_can_need_each_other() {
        let all = 0..300;
        let needed = all
            .clone()
            .map(|n| format!("p{n} = {{ path = \"../p{n}\" }}\n"));
        let needed: String = needed.collect();
        let files = all.map(|n| {
            let text = format!("[package]\nname = \"p{n}\"\n[dependencies]\n{needed}");
            (format!("p{n}/Cargo.toml"), text)
        });
        let files: Vec<(String, String)> = files.collect();
        let files: Vec<_> = files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let start = zeroday_rust::thread_time();
        assert_eq!(found(&files).packages.len(), 300);
        let time = zeroday_rust::thread_time() - start;
        assert!(time.as_secs() < 30, "{time:?}");
    }

    /// cargo then uses this one in place of the real one.
    #[test]
    fn a_package_that_replaces_another_is_real() {
        for line in [
            "[patch.crates-io]\nx = { path = \"tests/x\" }",
            "[patch.\"https://example.com/x\"]\nx = { path = \"tests/x\" }",
            "[replace]\n\"x:1.0.0\" = { path = \"tests/x\" }",
        ] {
            let app = format!("[package]\nname = \"app\"\n[dependencies]\nx = \"1\"\n{line}");
            let found = found(&[
                ("Cargo.toml", &app),
                ("tests/x/Cargo.toml", "[package]\nname = \"x\""),
            ]);
            let tests = found.packages.iter().filter(|package| package.is_test);
            assert_eq!(tests.count(), 0, "{line}");
        }
    }

    #[test]
    fn a_project_can_be_only_examples() {
        let found = found(&[
            ("Cargo.toml", "[workspace]\nmembers = [\"examples/*\"]"),
            ("examples/shop/Cargo.toml", "[package]\nname = \"shop\""),
        ]);
        assert_eq!(found.packages.len(), 1);
        assert!(!found.packages[0].is_test);
    }

    #[test]
    fn dependencies_can_have_another_name() {
        let found = found(&[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"
                [workspace.dependencies]\nshared = { path = \"libs/shared\" }
                [dependencies]\npay = { package = \"stripe-rust\", version = \"1\" }
                sqlx = \"0.8\"\nour-db = { path = \"db\" }
                [dev-dependencies]\nsqlx = { path = \"fake\" }",
            ),
            (
                "db/Cargo.toml",
                "[package]\nname = \"db\"\n[target.'cfg(unix)'.dependencies]\nshared.workspace = true",
            ),
            (
                "libs/shared/Cargo.toml",
                "[package]\nname = \"shared-code\"",
            ),
            ("fake/Cargo.toml", "[package]\nname = \"sqlx\""),
            ("other/Cargo.toml", "[package]\nname = \"std\""),
            ("other/db/Cargo.toml", "[package]\nname = \"db\""),
        ]);
        let names: Vec<_> = found.packages.iter().map(|p| &*p.name).collect();
        let expected = [
            "app",
            "db",
            "fake/sqlx",
            "other/std",
            "other/db/db",
            "shared_code",
        ];
        assert_eq!(names, expected);
        let others = |index: usize| {
            let others = found.packages[index].others.iter();
            let mut others: Vec<_> = others.map(|(a, b)| (&**a, &**b)).collect();
            others.sort();
            others
        };
        assert_eq!(others(0), [("our_db", "db"), ("pay", "stripe_rust")]);
        assert_eq!(others(1), [("shared", "shared_code")]);
        assert_eq!(others(2), [("sqlx", "fake/sqlx")]);
    }

    #[test]
    fn a_dependency_can_lead_to_a_place_we_do_not_know() {
        let package = "[package]\nname = \"db\"\n[lib]\nname = \"db_core\"\n[dependencies]\n";
        for (line, is_unknown) in [
            ("shared.workspace = true", true),
            ("shared = { path = \"../link-to-shared\" }", true),
            ("shared = { path = \"../shared\" }", false),
            ("shared = \"1\"", false),
        ] {
            let found = found(&[
                ("db/Cargo.toml", &format!("{package}{line}")),
                ("shared/Cargo.toml", "[package]\nname = \"shared\""),
            ]);
            assert_eq!(found.packages[0].needs_unknown, is_unknown, "{line}");
            assert_eq!(found.packages[0].published_as, "db");
        }
    }

    #[test]
    fn programs_can_start_anywhere() {
        let found = found(&[(
            "Cargo.toml",
            "[package]\nname = \"app\"\n[lib]\npath = \"src/lib.txt\"
            [[bin]]\nname = \"my-tool\"\npath = \"tool.rs\"",
        )]);
        let starts = &found.packages[0].starts;
        assert_eq!(starts[0], ("src/lib.txt".to_owned(), String::new()));
        assert_eq!(starts[1], ("tool.rs".to_owned(), "bin::my_tool".to_owned()));
        assert_eq!(found.problems.len(), 1);
        assert!(found.problems[0].what.contains("src/lib.txt"));
    }

    #[test]
    fn a_package_can_list_all_its_programs() {
        let found = found(&[(
            "Cargo.toml",
            "[package]\nname = \"my-app\"\nautotests = false\nautobins = false\nautobenches = true
            [[test]]\nname = \"all\"\n[[test]]\nname = \"slow\"\npath = \"slow.rs\"
            [[bin]]\nname = \"my-app\"\n[[bench]]\nname = \"fast\"",
        )]);
        let package = &found.packages[0];
        assert_eq!(package.only_listed, ["bin", "tests"]);
        let starts = package.starts.iter();
        let starts: Vec<_> = starts
            .map(|(path, name)| format!("{path} {name}"))
            .collect();
        let expected = [
            "src/bin/my-app.rs bin::my_app",
            "src/bin/my-app/main.rs bin::my_app",
            "src/main.rs bin::my_app",
            "tests/all.rs tests::all",
            "tests/all/main.rs tests::all",
            "slow.rs tests::slow",
        ];
        assert_eq!(starts, expected);
    }

    #[test]
    fn a_broken_manifest_is_a_problem() {
        let found = found(&[("a/Cargo.toml", "[package")]);
        assert_eq!(found.problems[0].path, "a/Cargo.toml");
    }
}
