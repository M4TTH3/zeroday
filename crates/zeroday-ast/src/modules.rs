//! Works out which module each file is.
//!
//! This starts at the files where a program or library starts, such as
//! `src/main.rs`, and follows every `mod name;` from there, like Rust does.

use std::collections::{HashMap, HashSet};

use crate::names::MAX_LENGTH;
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
    /// What its code calls the packages it uses.
    pub dependencies: HashSet<String>,
    /// What other packages call it in their `Cargo.toml`. Its `[lib]` can have
    /// another name.
    pub published_as: String,
    /// Whether we could not find out where one of its dependencies leads.
    pub needs_unknown: bool,
    /// Files where a program or library starts that are not in a usual place.
    /// Each has the name of the program, such as `bin::tool`. For the library it
    /// is empty.
    pub starts: Vec<(String, String)>,
    /// Whether it is only there to test others, or to show how to use them.
    pub is_test: bool,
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
    /// Whether it is part of a library, so that other packages can use it.
    pub is_library: bool,
    /// Whether it is only compiled for tests.
    pub is_test: bool,
    /// The number of its package, or `None` if it is in no package.
    pub package: Option<usize>,
    /// Whether a `#[cfg]` decides if it is compiled.
    pub is_conditional: bool,
    /// Whether the module is in several files, because of an `include!`.
    pub is_in_parts: bool,
    /// The lines such as `mod name;` that lead to it, each with the number of its file. There
    /// are several ways after `#[cfg(a)] mod name; #[cfg(b)] mod name;`.
    pub ways: Vec<Vec<(usize, NodeId)>>,
}

/// Where all files belong.
pub struct Homes {
    /// At least one for each file, in the same order. A library and a program
    /// can both use a file, for example.
    pub homes: Vec<Vec<Home>>,
    /// Every `mod name;` without a file, as the number of the file it is in and
    /// the place there.
    pub missing: Vec<(usize, Span)>,
    /// Files that are in so many modules that we did not look at all of them.
    pub in_too_many: Vec<usize>,
}

/// Works out where all files belong.
pub fn find(files: &[(String, Tree)], packages: &[Package]) -> Homes {
    let paths = files.iter().map(|(path, _)| path.as_str());
    let mut finder = Finder {
        files,
        numbers: paths.zip(0..).collect(),
        homes: vec![Vec::new(); files.len()],
        missing: Vec::new(),
        in_too_many: Vec::new(),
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
            let Some(&file) = path.and_then(|path| finder.numbers.get(path.as_str())) else {
                continue;
            };
            let start = Start::named(name);
            // `[[bin]] path = "src/main.rs"` says nothing new.
            let is_known = |(other, known, package): &(usize, Start, Option<usize>)| {
                (*other, *package) == (file, Some(number)) && known.is_like(&start)
            };
            if !starts.iter().any(is_known) {
                starts.push((file, start, Some(number)));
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
        let home = Home::of_start(&start, is_alone, name, package);
        finder.follow(file, home, folder_of(&files[file].0).to_owned());
    }

    // No `mod` leads to the rest, so their path has to do.
    let homes = finder.homes.into_iter().zip(files).zip(own);
    let homes = homes.map(|((mut homes, (path, _)), package)| {
        if homes.is_empty() {
            let package = package.first().copied();
            let (name, folder) = describe(package);
            homes.push(Home::by_path(inside(path, folder), name, package));
        }
        for home in &mut homes {
            home.is_test |= home.package.is_some_and(|number| packages[number].is_test);
        }
        homes.sort_by_key(|home| home.is_test);
        homes
    });
    // A file can be looked at twice.
    finder.missing.sort();
    finder.missing.dedup();
    finder.in_too_many.dedup();
    Homes {
        homes: homes.collect(),
        missing: finder.missing,
        in_too_many: finder.in_too_many,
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

    /// Whether the code in the file means the same for both. Only the name of the program
    /// can be another one.
    fn is_like(&self, other: &Start) -> bool {
        (self.name.is_empty(), self.is_test) == (other.name.is_empty(), other.is_test)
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
    /// The one of a file where a program or library starts. `is_alone` is set for a
    /// program without a library.
    fn of_start(start: &Start, is_alone: bool, name: &str, package: Option<usize>) -> Self {
        let is_library = start.name.is_empty();
        let root = match is_library || is_alone {
            true => name.to_owned(),
            false => format!("{name}::{}", start.name),
        };
        Home {
            module: root.clone(),
            root,
            is_library,
            is_test: start.is_test,
            package,
            is_conditional: false,
            is_in_parts: false,
            ways: vec![Vec::new()],
        }
    }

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
            is_library: false,
            is_test: own_program == 2,
            package,
            is_conditional: false,
            is_in_parts: false,
            ways: vec![Vec::new()],
        }
    }
}

struct Finder<'a> {
    files: &'a [(String, Tree)],
    numbers: HashMap<&'a str, usize>,
    homes: Vec<Vec<Home>>,
    missing: Vec<(usize, Span)>,
    in_too_many: Vec<usize>,
}

/// How much code is looked at again because a file is in several modules, in
/// nodes. That is about 100,000 lines.
const MAX_AGAIN: usize = 2_000_000;

/// How many modules one file can be. A helper for tests can be in one for each
/// test program.
const MAX_HOMES: usize = 200;

impl Finder<'_> {
    /// Gives a file its home, and all files it leads to. `folder` is where the
    /// files of its modules are.
    fn follow(&mut self, file: usize, home: Home, folder: String) {
        let mut todo = vec![(file, home, folder)];
        while let Some((file, home, folder)) = todo.pop() {
            let known = &mut self.homes[file];
            let same = known.iter().position(|one| one.module == home.module);
            match same {
                // Code is real if anybody uses it outside of tests.
                Some(same) if known[same].is_test && !home.is_test => {
                    known.remove(same);
                }
                Some(same) => {
                    known[same].is_conditional &= home.is_conditional;
                    known[same].is_in_parts |= home.is_in_parts;
                    if known[same].ways.len() < MAX_HOMES {
                        known[same].ways.extend(home.ways);
                    }
                    continue;
                }
                None => {}
            }
            let (path, tree) = &self.files[file];
            // Files that lead to each other would go on forever.
            let is_too_much = known.len() == MAX_HOMES
                || home.module.len() > MAX_LENGTH
                || (known.len() + 1) * tree.size() > MAX_AGAIN;
            if is_too_much && !known.is_empty() {
                self.in_too_many.push(file);
                continue;
            }
            let number = known.len();
            known.push(home.clone());
            for id in tree.nodes() {
                let Some(target) = Target::of(tree, id, folder_of(path), &folder) else {
                    continue;
                };
                let mut was_found = false;
                for (path, folder) in &target.places {
                    let Some(&next) = self.numbers.get(path.as_str()) else {
                        continue;
                    };
                    was_found = true;
                    if target.is_part {
                        self.homes[file][number].is_in_parts = true;
                    }
                    let mut ways = home.ways.clone();
                    ways.iter_mut().for_each(|way| way.push((file, id)));
                    let home = Home {
                        ways,
                        module: match target.name.is_empty() {
                            true => home.module.clone(),
                            false => format!("{}::{}", home.module, target.name),
                        },
                        is_test: home.is_test || tree.is_test(id),
                        is_conditional: home.is_conditional || target.is_conditional,
                        is_in_parts: target.is_part,
                        ..home.clone()
                    };
                    todo.push((next, home, folder.clone()));
                }
                // Other files are listed already.
                let is_rust = target.places.iter().any(|(path, _)| path.ends_with(".rs"));
                if !was_found && is_rust {
                    self.missing.push((file, tree.node(id).span));
                }
            }
        }
    }
}

/// What a line such as `mod name;` leads to.
struct Target {
    /// With the modules around it in the same file.
    name: String,
    /// Where the file can be, each with the folder for the modules in it.
    places: Vec<(String, String)>,
    /// Whether the file is a part of this module, and not one of its own.
    is_part: bool,
    is_conditional: bool,
}

impl Target {
    /// `beside` is the folder the file is in, and `folder` the one where the
    /// files of its modules are.
    fn of(tree: &Tree, id: NodeId, beside: &str, folder: &str) -> Option<Self> {
        let name = match tree.kind(id) {
            Kind::Module { name, items: None } => Some(tree.text(*name)),
            Kind::Macro { path, .. } if tree.text(tree.node(*path).span).ends_with("include") => {
                None
            }
            _ => return None,
        };
        let mut around: Vec<(NodeId, &str)> = Vec::new();
        for outer in tree.around(id) {
            match tree.kind(outer) {
                Kind::Module { name, .. } => around.push((outer, tree.text(*name))),
                Kind::Other { name: kind, .. } if *kind == "macro_rules" && name.is_some() => {
                    return None;
                }
                _ => {}
            }
        }
        around.reverse();
        let is_conditional = std::iter::once(id)
            .chain(around.iter().map(|&(outer, _)| outer))
            .any(|id| {
                let mut extras = tree.extra(id).iter();
                extras.any(|&extra| tree.text(tree.node(extra).span).contains("cfg"))
            });
        let names: Vec<&str> = around.iter().map(|(_, name)| *name).chain(name).collect();
        let Some(name) = name else {
            let Kind::Macro { args, .. } = tree.kind(id) else {
                return None;
            };
            let [arg] = args[..] else { return None };
            let path = clean_path(&format!("{beside}/{}", given_text(tree, arg)?))?;
            return Some(Target {
                name: names.join("::"),
                places: vec![(path, folder.to_owned())],
                is_part: true,
                is_conditional,
            });
        };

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
        Some(Target {
            name: names.join("::"),
            places,
            is_part: false,
            is_conditional,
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
        let text = |id: NodeId| given_text(tree, id);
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

/// The path in a text such as `"a.rs"`.
fn given_text(tree: &Tree, id: NodeId) -> Option<String> {
    match tree.kind(id) {
        Kind::Literal(Literal::Text) => {
            let text = tree.text(tree.node(id).span);
            let text = text.trim_start_matches('r').trim_matches('#');
            Some(text.trim_matches('"').to_owned())
        }
        _ => None,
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
                is_library: false,
                is_test,
                package: None,
                is_conditional: false,
                is_in_parts: false,
                ways: vec![Vec::new()],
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
