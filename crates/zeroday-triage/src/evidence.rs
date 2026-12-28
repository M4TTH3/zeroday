use std::collections::BTreeMap;
use std::ops::Range;

use zeroday_ast::{File, FileId, Kind, NodeId, Span};
use zeroday_sdk::{Finding, Opened, Sources, secrets};

use crate::print::print;

/// Jev gets worse with more text, so anything longer is left to a person. This
/// is a function of about 300 lines.
const MAX_LENGTH: usize = 12_000;

/// How many constants are shown with a function.
const MAX_CONSTANTS: usize = 10;

/// How many lines around a text are shown, on each side.
const NEARBY: usize = 20;

/// The code Jev needs to see for one finding, by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence(pub(crate) BTreeMap<&'static str, String>);

/// Collects what Jev needs to see. `opened` is the file of the finding. Gives
/// `None` if it is too much to judge well.
pub fn evidence(sources: &Sources, finding: &Finding, opened: &Opened) -> Option<Evidence> {
    let evidence = match sources.project().find(finding.path()) {
        Some(file) => around_code(sources, file, finding.range()),
        None => around_text(&opened.text, finding.range(), &opened.secrets),
    };
    let length: usize = evidence.0.values().map(String::len).sum();
    (length <= MAX_LENGTH).then_some(evidence)
}

fn around_code(sources: &Sources, id: FileId, range: Range<usize>) -> Evidence {
    let file = sources.project().file(id);
    let secrets = sources.secrets(id);
    let tree = &file.tree;
    let matched = Span {
        start: range.start as u32,
        end: range.end as u32,
    };
    let around = item_around(file, matched);
    let mut function = constants(sources, file, around);
    function += &print(tree, with_attributes(file, around), Some(matched), secrets);
    Evidence(BTreeMap::from([
        ("matched", print(tree, matched, None, secrets)),
        ("function", function),
    ]))
}

/// The closest function around some code. If there is none, the whole item, such
/// as a `const`.
fn item_around(file: &File, span: Span) -> NodeId {
    let tree = &file.tree;
    let mut node = tree.root();
    let mut found = node;
    loop {
        let mut next = None;
        tree.each_child(node, &mut |child| {
            if tree.node(child).span.contains(span) {
                next = Some(child);
            }
        });
        let Some(child) = next else {
            return found;
        };
        let is_item = matches!(tree.kind(node), Kind::File { .. } | Kind::Module { .. });
        if is_item || matches!(tree.kind(child), Kind::Function { .. }) {
            found = child;
        }
        node = child;
    }
}

/// `#[test]` says a lot about the function below it.
fn with_attributes(file: &File, node: NodeId) -> Span {
    let span = file.tree.node(node).span;
    let extra = file.tree.extra(node).iter();
    let starts = extra.map(|&id| file.tree.node(id).span.start);
    Span {
        start: starts.fold(span.start, u32::min),
        ..span
    }
}

/// The constants a function uses, since they say what a name stands for.
fn constants(sources: &Sources, file: &File, function: NodeId) -> String {
    let project = sources.project();
    let mut found = Vec::new();
    for id in file.tree.inside(function) {
        for place in file
            .names
            .globals(id)
            .iter()
            .flat_map(|name| project.defined(name))
        {
            let kind = project.file(place.file).tree.kind(place.node);
            let is_new = !found.contains(place) && place.node != function;
            if matches!(kind, Kind::Global { .. }) && is_new && found.len() < MAX_CONSTANTS {
                found.push(*place);
            }
        }
    }
    let mut text = String::new();
    for place in found {
        let home = project.file(place.file);
        let span = home.tree.node(place.node).span;
        text += &print(&home.tree, span, None, sources.secrets(place.file));
        text += "\n";
    }
    text
}

fn around_text(text: &str, range: Range<usize>, secrets: &[Range<usize>]) -> Evidence {
    let before = text[..range.start].rmatch_indices('\n').nth(NEARBY);
    let after = text[range.end..].match_indices('\n').nth(NEARBY);
    let start = before.map_or(0, |(at, _)| at + 1);
    let end = after.map_or(text.len(), |(at, _)| range.end + at);
    let part = |range| {
        let text = secrets::hide(text, range, secrets);
        text.replace(">>>", "> > >").replace("<<<", "< < <")
    };
    let matched = part(range.clone());
    let nearby = format!(
        "{}>>>{matched}<<<{}",
        part(start..range.start),
        part(range.end..end)
    );
    Evidence(BTreeMap::from([("matched", matched), ("nearby", nearby)]))
}

#[cfg(test)]
mod tests {
    use zeroday_ast::{Package, Project};
    use zeroday_sdk::{Findings, ProjectCx, Texts};

    use super::*;

    /// The evidence for the code between `[[` and `]]` in the first file.
    fn see(files: &[(&str, &str)]) -> Option<Evidence> {
        let (path, marked) = files[0];
        let start = marked.find("[[").unwrap() + 2;
        let wanted = &marked[start..marked.find("]]").unwrap()];
        let texts = Files(
            files.iter().map(|(path, _)| path.to_string()).collect(),
            files
                .iter()
                .map(|(_, text)| text.replace("[[", "").replace("]]", ""))
                .collect(),
        );
        let rust = texts
            .0
            .iter()
            .zip(&texts.1)
            .filter(|(path, _)| path.ends_with(".rs"));
        let trees = rust.map(|(path, code)| (path.clone(), zeroday_rust::read(code.clone())));
        let package = Package {
            name: "app".into(),
            ..Package::default()
        };
        let project = Project::new(trees.collect(), vec![package]);
        let sources = Sources::new(&project, &texts);

        let cx = ProjectCx::new(&sources);
        let mut out = Findings::new(1, true);
        match cx.files().find(|file| file.path() == path) {
            Some(file) => out.report(file.find(|code| code.text() == wanted)[0], ""),
            None => out.report(cx.find_text(path, wanted).remove(0), ""),
        };
        let finding = out.finish().findings.remove(0);
        evidence(&sources, &finding, &sources.open(path).unwrap())
    }

    struct Files(Vec<String>, Vec<String>);

    impl Texts for Files {
        fn paths(&self) -> &[String] {
            &self.0
        }

        fn read(&self, path: &str) -> Option<String> {
            let index = self.0.iter().position(|p| p == path)?;
            Some(self.1[index].clone())
        }
    }

    fn function(files: &[(&str, &str)]) -> String {
        see(files).unwrap().0["function"].clone()
    }

    #[test]
    fn shows_the_closest_function_with_its_attributes() {
        let code = "struct A; impl A { #[test] fn f() { [[x.unwrap()]]; } fn other() {} }";
        assert_eq!(
            function(&[("src/lib.rs", code)]),
            "#[test]\nfn f() {\n    >>>x.unwrap()<<<;\n}"
        );
    }

    #[test]
    fn shows_the_constants_it_uses() {
        let code = "use crate::names::TABLE; fn f() { [[query(TABLE)]]; }";
        let names = "pub const TABLE: &str = \"users\"; pub const OTHER: u8 = 1;";
        assert_eq!(
            function(&[("src/lib.rs", code), ("src/names.rs", names)]),
            "pub const TABLE: &str = \"users\";\nfn f() {\n    >>>query(TABLE)<<<;\n}"
        );
    }

    #[test]
    fn shows_the_whole_item_outside_of_functions() {
        let code = "struct A; mod a { const KEY: &str = [[\"abc\"]]; const B: u8 = 1; }";
        assert_eq!(
            function(&[("src/lib.rs", code)]),
            "const KEY: &str = >>>\"abc\"<<<;"
        );
    }

    #[test]
    fn shows_lines_around_a_text() {
        let lines: Vec<String> = (1..=50).map(|n| format!("line {n}")).collect();
        let text = lines.join("\n").replace("line 30", "line [[30]]");
        let evidence = see(&[("a.sql", &text)]).unwrap().0;
        assert_eq!(evidence["matched"], "30");
        let nearby = &evidence["nearby"];
        assert!(nearby.contains("line >>>30<<<\nline 31"), "{nearby}");
        assert!(
            nearby.starts_with("line 10\n") && nearby.ends_with("\nline 50"),
            "{nearby}"
        );
    }

    #[test]
    fn too_much_code_is_not_shown() {
        let code = format!("fn f() {{ [[x.unwrap()]]; {} }}", "a.b(c);".repeat(3000));
        assert_eq!(see(&[("src/lib.rs", &code)]), None);
    }
}
