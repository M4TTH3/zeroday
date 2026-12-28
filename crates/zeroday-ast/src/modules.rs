//! Works out which module each file is.
//!
//! This starts at the files where a program or library starts, such as
//! `src/main.rs`, and follows every `mod name;` from there, like Rust does.

use std::collections::{HashMap, HashSet};

use crate::{Kind, Literal, NodeId, Span, Tree};

/// A Rust package in the project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    /// The folder with its `Cargo.toml`. Empty for the top folder.
    pub folder: String,
    /// What its full names start with, such as `my_app`. No other package has
    /// the same one.
    pub name: String,
    /// Packages that are called something else in its code. `dep` is `name` for
    /// `dep = { package = "name" }`.
    pub others: HashMap<String, String>,
    /// Files where a program or library starts that are not in a usual place.
    /// Each has the name of the program, such as `bin::tool`. For the library it
    /// is empty.
    pub starts: Vec<(String, String)>,
}

/// The name of code that is in no package, such as a single file.
pub const NO_PACKAGE: &str = "crate";

/// Where a file belongs.
#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    /// The module it is, such as `my_app::handlers::user`.
    pub module: String,
    /// What `crate` means in it.
    pub root: String,
    /// Whether it is only compiled for tests.
    pub is_test: bool,
    /// The number of its package, or `None` if it is in no package.
    pub package: Option<usize>,
}

/// Where all files belong.
pub struct Homes {
    /// One for each file, in the same order.
    pub homes: Vec<Home>,
    /// Every `mod name;` without a file, as the number of the file it is in and
    /// the place there.
    pub missing: Vec<(usize, Span)>,
}

/// Works out where all files belong.
pub fn find(files: &[(String, Tree)], packages: &[Package]) -> Homes {
    let paths = files.iter().map(|(path, _)| path.as_str());
    let mut finder = Finder {
        files,
        numbers: paths.zip(0..).collect(),
        homes: vec![None; files.len()],
        missing: Vec::new(),
    };
    let folders: HashMap<&str, usize> = packages
        .iter()
        .map(|package| package.folder.as_str())
        .zip(0..)
        .collect();
    // The packages in the folders above a file, from the inside out.
    let packages_of = |path: &str| -> Vec<usize> {
        let above = std::iter::successors(Some(folder_of(path)), |folder| {
            (!folder.is_empty()).then(|| folder_of(folder))
        });
        above
            .filter_map(|folder| folders.get(folder).copied())
            .collect()
    };
    let own = files.iter().map(|(path, _)| packages_of(path));
    let own: Vec<Vec<usize>> = own.collect();
    let describe = |number: Option<usize>| match number {
        Some(number) => (
            packages[number].name.as_str(),
            packages[number].folder.as_str(),
        ),
        None => (NO_PACKAGE, ""),
    };

    // The library goes first, because a file can also be used by the program.
    let mut starts: Vec<(usize, Start, Option<usize>)> = Vec::new();
    for (number, (path, _)) in files.iter().enumerate() {
        // Cargo does not care about other packages in the folders below, so
        // `src/lib.rs` belongs to the top even if there is a `src/Cargo.toml`.
        let all = own[number].iter().copied().map(Some);
        let none = own[number].is_empty().then_some(None);
        for package in all.chain(none) {
            let (_, folder) = describe(package);
            if let Some(start) = Start::usual(inside(path, folder)) {
                starts.push((number, start, package));
            }
        }
    }
    for (number, package) in packages.iter().enumerate() {
        for (path, name) in &package.starts {
            let path = clean_path(&format!("{}/{path}", package.folder));
            if let Some(&file) = path.and_then(|path| finder.numbers.get(path.as_str())) {
                starts.push((file, Start::named(name), Some(number)));
            }
        }
    }
    let with_library: HashSet<Option<usize>> = starts
        .iter()
        .filter(|(_, start, _)| start.name.is_empty())
        .map(|(_, _, package)| *package)
        .collect();
    starts.sort_by_key(|(_, start, _)| !start.name.is_empty());
    for (file, start, package) in starts {
        let (name, _) = describe(package);
        let is_alone = start.name == MAIN && !with_library.contains(&package);
        let root = match start.name.is_empty() || is_alone {
            true => name.to_owned(),
            false => format!("{name}::{}", start.name),
        };
        let home = Home {
            module: root.clone(),
            root,
            is_test: start.is_test,
            package,
        };
        finder.follow(file, home, folder_of(&files[file].0).to_owned());
    }

    // No `mod` leads to the rest, so their path has to do.
    let homes = finder.homes.into_iter().zip(files).zip(own);
    let homes = homes.map(|((home, (path, _)), package)| {
        home.unwrap_or_else(|| {
            let package = package.first().copied();
            let (name, folder) = describe(package);
            Home::by_path(inside(path, folder), name, package)
        })
    });
    // A file can be looked at twice.
    finder.missing.sort();
    finder.missing.dedup();
    Homes {
        homes: homes.collect(),
        missing: finder.missing,
    }
}

/// What we call the program in `src/main.rs` if there is a library too.
const MAIN: &str = "main";

/// A file where a program or library starts.
struct Start {
    name: String,
    is_test: bool,
}

impl Start {
    fn named(name: &str) -> Self {
        let is_test = TEST_FOLDERS
            .iter()
            .any(|folder| name.starts_with(&format!("{folder}::")));
        Start {
            name: name.to_owned(),
            is_test,
        }
    }

    /// The places Cargo looks at by itself.
    fn usual(path: &str) -> Option<Self> {
        let parts: Vec<&str> = path.strip_suffix(".rs")?.split('/').collect();
        let name = match parts[..] {
            ["src", "lib"] => String::new(),
            ["src", "main"] => MAIN.to_owned(),
            ["build"] => "build".to_owned(),
            ["src", "bin", name] | ["src", "bin", name, "main"] => format!("bin::{name}"),
            [folder, name] | [folder, name, "main"] if TEST_FOLDERS.contains(&folder) => {
                format!("{folder}::{name}")
            }
            _ => return None,
        };
        Some(Start::named(&name.replace('-', "_")))
    }
}

/// Everything in here is only for tests.
const TEST_FOLDERS: [&str; 3] = ["tests", "benches", "examples"];

impl Home {
    /// A guess for a file that no `mod` leads to. `path` starts at the package.
    fn by_path(path: &str, package_name: &str, package: Option<usize>) -> Self {
        let path = path.strip_suffix(".rs").unwrap_or(path);
        let parts: Vec<&str> = path.split('/').collect();
        let parts = parts.strip_suffix(&["mod"]).unwrap_or(&parts);
        let own_program = match parts {
            [folder, _, ..] if TEST_FOLDERS.contains(folder) => 2,
            ["src", "bin", _, ..] => 3,
            _ => 0,
        };
        let join = |parts: &[&str]| {
            let parts = parts.iter().filter(|part| **part != "src");
            let all: Vec<&str> = std::iter::once(&package_name)
                .chain(parts)
                .copied()
                .collect();
            all.join("::")
        };
        Home {
            module: join(parts),
            root: join(&parts[..own_program]),
            is_test: own_program == 2,
            package,
        }
    }
}

struct Finder<'a> {
    files: &'a [(String, Tree)],
    numbers: HashMap<&'a str, usize>,
    homes: Vec<Option<Home>>,
    missing: Vec<(usize, Span)>,
}

impl Finder<'_> {
    /// Gives a file its home, and all files it leads to. `folder` is where the
    /// files of its modules are.
    fn follow(&mut self, file: usize, home: Home, folder: String) {
        let mut todo = vec![(file, home, folder)];
        while let Some((file, home, folder)) = todo.pop() {
            // The first one counts, but real code wins over test code.
            let is_new = match &self.homes[file] {
                None => true,
                Some(known) => known.is_test && !home.is_test,
            };
            if !is_new {
                continue;
            }
            let (path, tree) = &self.files[file];
            for id in tree.nodes() {
                let Some(target) = Target::of(tree, id, folder_of(path), &folder) else {
                    continue;
                };
                let mut was_found = false;
                for (path, folder) in target.places {
                    let Some(&next) = self.numbers.get(path.as_str()) else {
                        continue;
                    };
                    was_found = true;
                    let home = Home {
                        module: format!("{}::{}", home.module, target.name),
                        is_test: home.is_test || tree.is_test(id),
                        ..home.clone()
                    };
                    todo.push((next, home, folder));
                }
                if !was_found {
                    self.missing.push((file, tree.node(id).span));
                }
            }
            self.homes[file] = Some(home);
        }
    }
}

/// What a line such as `mod name;` leads to.
struct Target {
    /// With the modules around it in the same file.
    name: String,
    /// Where the file can be, each with the folder for the modules in it.
    places: Vec<(String, String)>,
}

impl Target {
    /// `beside` is the folder the file is in, and `folder` the one where the
    /// files of its modules are.
    fn of(tree: &Tree, id: NodeId, beside: &str, folder: &str) -> Option<Self> {
        let Kind::Module { name, items: None } = tree.kind(id) else {
            return None;
        };
        let name = tree.text(*name);
        let mut around: Vec<(NodeId, &str)> = Vec::new();
        for outer in tree.around(id) {
            match tree.kind(outer) {
                Kind::Module { name, .. } => around.push((outer, tree.text(*name))),
                Kind::Other { name, .. } if *name == "macro_rules" => return None,
                _ => {}
            }
        }
        around.reverse();

        let mut folder = folder.to_owned();
        let mut given_from = beside.to_owned();
        for &(outer, name) in &around {
            folder = match GivenPaths::of(tree, outer).always {
                Some(path) => format!("{given_from}/{path}"),
                None => format!("{folder}/{name}"),
            };
            given_from.clone_from(&folder);
        }
        let given = GivenPaths::of(tree, id);
        let mut places = Vec::new();
        for path in given.always.iter().chain(&given.sometimes) {
            if let Some(path) = clean_path(&format!("{given_from}/{path}")) {
                let folder = folder_of(&path).to_owned();
                places.push((path, folder));
            }
        }
        if given.always.is_none() {
            let own_folder = clean_path(&format!("{folder}/{name}"))?;
            for path in [format!("{own_folder}.rs"), format!("{own_folder}/mod.rs")] {
                places.push((path, own_folder.clone()));
            }
        }
        let names: Vec<&str> = around.iter().map(|(_, name)| *name).chain([name]).collect();
        Some(Target {
            name: names.join("::"),
            places,
        })
    }
}

/// The paths in `#[path = "a.rs"]` and `#[cfg_attr(unix, path = "a.rs")]`.
#[derive(Default)]
struct GivenPaths {
    always: Option<String>,
    sometimes: Vec<String>,
}

impl GivenPaths {
    fn of(tree: &Tree, module: NodeId) -> Self {
        let mut given = GivenPaths::default();
        let text = |id: NodeId| match tree.kind(id) {
            Kind::Literal(Literal::Text) => {
                let text = tree.text(tree.node(id).span);
                let text = text.trim_start_matches('r').trim_matches('#');
                Some(text.trim_matches('"').to_owned())
            }
            _ => None,
        };
        for &attribute in tree.extra(module) {
            let Kind::Attribute { path, args } = tree.kind(attribute) else {
                continue;
            };
            match tree.text(tree.node(*path).span) {
                "path" => given.always = args.first().and_then(|&arg| text(arg)),
                "cfg_attr" => {
                    let paths = args.iter().filter_map(|&arg| match tree.kind(arg) {
                        Kind::Named { name, value } if tree.text(*name) == "path" => text(*value),
                        _ => None,
                    });
                    given.sometimes.extend(paths);
                }
                _ => {}
            }
        }
        given
    }
}

/// The folder a file or folder is in.
fn folder_of(path: &str) -> &str {
    path.rfind('/').map_or("", |end| &path[..end])
}

/// The part of a path after a folder it is in.
fn inside<'a>(path: &'a str, folder: &str) -> &'a str {
    let rest = path.strip_prefix(folder).unwrap_or(path);
    rest.trim_start_matches('/')
}

/// Removes every `.` and `..` from a path. Gives `None` if it leaves the project.
pub fn clean_path(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_says_which_module_a_file_is() {
        for (path, module, root, is_test) in [
            ("src/a/b.rs", "app::a::b", "app", false),
            ("src/a/mod.rs", "app::a", "app", false),
            ("src/tests/a.rs", "app::tests::a", "app", false),
            (
                "src/bin/tool/x.rs",
                "app::bin::tool::x",
                "app::bin::tool",
                false,
            ),
            (
                "tests/web/x.rs",
                "app::tests::web::x",
                "app::tests::web",
                true,
            ),
            ("other/x.rs", "app::other::x", "app", false),
        ] {
            let expected = Home {
                module: module.into(),
                root: root.into(),
                is_test,
                package: None,
            };
            assert_eq!(Home::by_path(path, "app", None), expected, "{path}");
        }
    }

    #[test]
    fn paths_are_cleaned() {
        assert_eq!(clean_path("src/./a/../b.rs").as_deref(), Some("src/b.rs"));
        assert_eq!(clean_path("/src//b.rs").as_deref(), Some("src/b.rs"));
        assert_eq!(clean_path("src/../../b.rs"), None);
    }
}
