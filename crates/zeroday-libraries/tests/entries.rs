//! All that our library files say, as one text file. It shows what a change of them does, also if no
//! other test is about that library.

use std::collections::HashSet;
use std::path::Path;

/// Everything for one name stays in its order, because the first type that fits is the answer.
fn sorted() -> String {
    let files = zeroday_libraries::rust();
    let mut all: Vec<String> = files.iter().flat_map(|file| file.lines()).collect();
    let name = |line: &String| line.split_once(": ").map(|(name, _)| name.to_owned());
    all.sort_by_cached_key(name);
    all.join("\n") + "\n"
}

/// Run it with `UPDATE_SNAPSHOTS=1` to save a new one, and look at the diff after that.
#[test]
fn our_files_say_what_the_saved_list_says() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/entries.txt");
    let new = sorted();
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &new).unwrap();
    }
    let old = std::fs::read_to_string(&path).unwrap();
    if new == old {
        return;
    }
    let only_in = |one: &str, other: &str, mark: &str| -> Vec<String> {
        let others: HashSet<&str> = other.lines().collect();
        let lines = one.lines().filter(|line| !others.contains(line));
        lines.map(|line| format!("{mark} {line}")).collect()
    };
    let mut changes = only_in(&old, &new, "-");
    changes.extend(only_in(&new, &old, "+"));
    panic!(
        "{} lines changed, or only their order. If that is right, run `UPDATE_SNAPSHOTS=1 cargo \
         test -p zeroday-libraries`.\n{}",
        changes.len(),
        changes.join("\n")
    );
}
