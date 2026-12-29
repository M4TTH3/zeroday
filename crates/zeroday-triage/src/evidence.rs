use std::collections::BTreeMap;
use std::mem::discriminant;
use std::ops::Range;

use zeroday_ast::{File, Kind, NodeId, Place, Project, Span, Tree};
use zeroday_sdk::{Finding, Opened, Sources, secrets};

use crate::print::{print, shown_nodes};

/// Jev gets worse with more text, so anything longer is left to a person. This
/// is a function of about 300 lines.
const MAX_LENGTH: usize = 12_000;

/// How many lines around a text are shown, on each side.
const NEARBY: usize = 20;

/// What Jev needs to see for one finding.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Evidence {
    /// The code, by name. `matched` is what was found, and `function` or
    /// `nearby` is what is around it. `entry` is the call that leads a route into
    /// another function, since there can be several.
    pub state: BTreeMap<&'static str, String>,
    /// The functions in it, the closest to `matched` first, and then the constants.
    /// Helpers are asked about in this order.
    pub shown: Vec<Place>,
    /// Whether `function` has more than one.
    pub has_route: bool,
    /// Whether there are ways to `matched` that are not in `function`.
    pub has_others: bool,
}

impl Evidence {
    /// Evidence without a route.
    pub fn of<const N: usize>(state: [(&'static str, String); N]) -> Self {
        Evidence {
            state: BTreeMap::from(state),
            shown: Vec::new(),
            has_route: false,
            has_others: false,
        }
    }
}

/// Collects what Jev needs to see. `opened` is the file of the finding. Gives
/// `None` if it is too much to judge well.
pub fn evidence(sources: &Sources, finding: &Finding, opened: &Opened) -> Option<Evidence> {
    if finding.is_cut() {
        return None;
    }
    let evidence = match finding.place() {
        Some(place) => {
            let steps = finding.steps().iter().map(|step| step.place());
            let mut evidence = around_code(sources, place, steps)?;
            evidence.has_others = finding.has_others();
            if let Some(entry) = finding.entry() {
                let code = entry_code(sources, entry.place())?;
                evidence.state.insert("entry", code);
            }
            evidence
        }
        None => {
            let (mut evidence, lines) =
                around_text(&opened.text, finding.range(), &opened.secrets)?;
            evidence.shown = functions_in(sources.project(), finding.path(), lines);
            evidence
        }
    };
    let length: usize = evidence.state.values().map(String::len).sum();
    (length <= MAX_LENGTH).then_some(evidence)
}

/// Shows the call that leads to another function. If the function around it has
/// the same call more than once, it says which one is meant.
fn entry_code(sources: &Sources, call: Place) -> Option<String> {
    let tree = &sources.project().file(call.file).tree;
    let span = |node| tree.node(node).span;
    let secrets = sources.secrets(call.file);
    let mut text = print(tree, span(call.node), None, secrets, MAX_LENGTH)?;
    let code = tree.signature(span(call.node));
    let is_same = |&id: &NodeId| {
        // A line such as `save(&name);` has the same code as the call in it.
        discriminant(tree.kind(id)) == discriminant(tree.kind(call.node))
            && tree.signature(span(id)) == code
    };
    let same = tree.inside(item_around(tree, call.node)).filter(is_same);
    let same: Vec<NodeId> = same.collect();
    if same.len() > 1 {
        let number = same.iter().position(|&id| id == call.node)? + 1;
        text += &format!(" // number {number} of {} in this function", same.len());
    }
    Some(text)
}

/// Shows the function around some code, and those on the way to it.
fn around_code(
    sources: &Sources,
    place: Place,
    steps: impl Iterator<Item = Place>,
) -> Option<Evidence> {
    let mut items = Vec::new();
    for step in steps.chain([place]) {
        let node = item_around(&sources.project().file(step.file).tree, step.node);
        let item = Place { node, ..step };
        if !items.contains(&item) {
            items.push(item);
        }
    }
    let mut shown = Vec::new();
    let text = print_items(sources, &items, &mut shown, Some(place))?;
    shown[..items.len()].reverse();
    let file = sources.project().file(place.file);
    let matched = file.tree.node(place.node).span;
    let secrets = sources.secrets(place.file);
    let matched = print(&file.tree, matched, None, secrets, MAX_LENGTH)?;
    Some(Evidence {
        has_route: items.len() > 1,
        shown,
        ..Evidence::of([("matched", matched), ("function", text)])
    })
}

/// Writes functions or other items one after the other, below the constants that they
/// use. `matched` gets marks. Adds all of these to `shown`, and leaves out constants that
/// are in there. Gives `None` if it is too long.
fn print_items(
    sources: &Sources,
    items: &[Place],
    shown: &mut Vec<Place>,
    matched: Option<Place>,
) -> Option<String> {
    let mut text = String::new();
    let mut next = shown.len();
    shown.extend(items);
    // A constant can use another one.
    while let Some(&item) = shown.get(next) {
        text += &constants(sources, item, shown)?;
        if text.len() > MAX_LENGTH {
            return None;
        }
        next += 1;
    }
    for (number, &item) in items.iter().enumerate() {
        if number > 0 {
            text += "\n";
        }
        let file = sources.project().file(item.file);
        let secrets = sources.secrets(item.file);
        let span = with_attributes(file, item.node);
        let mark = matched.filter(|matched| matched.file == item.file);
        let mark = mark.map(|matched| file.tree.node(matched.node).span);
        let mark = mark.filter(|&mark| span.contains(mark));
        text += &print(&file.tree, span, mark, secrets, MAX_LENGTH)?;
        if text.len() > MAX_LENGTH {
            return None;
        }
    }
    Some(text)
}

/// The closest function around some code. If there is none, the whole item, such
/// as a `const`.
pub fn item_around(tree: &Tree, node: NodeId) -> NodeId {
    let mut item = node;
    for id in std::iter::once(node).chain(tree.around(node)) {
        match tree.kind(id) {
            Kind::Function { .. } => return id,
            Kind::File { .. } | Kind::Module { .. } => return item,
            _ => item = id,
        }
    }
    item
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

/// The constants that a function or constant uses, since they say what a name stands for.
/// Only those that are not shown yet. Gives `None` if they are too long.
fn constants(sources: &Sources, function: Place, shown: &mut Vec<Place>) -> Option<String> {
    let project = sources.project();
    let file = project.file(function.file);
    let mut text = String::new();
    // The function is shown too, so one that is far too long never fits.
    if file.tree.tokens(file.tree.node(function.node).span).len() > 2 * MAX_LENGTH {
        return None;
    }
    for id in shown_nodes(&file.tree, function.node) {
        for name in file.names.globals(id) {
            for &place in project.defined(name) {
                let home = project.file(place.file);
                let is_constant = matches!(home.tree.kind(place.node), Kind::Global { .. });
                if !is_constant || shown.contains(&place) {
                    continue;
                }
                shown.push(place);
                let span = with_attributes(home, place.node);
                let secrets = sources.secrets(place.file);
                text += &print(&home.tree, span, None, secrets, MAX_LENGTH - text.len())?;
                text += "\n";
                if text.len() > MAX_LENGTH {
                    return None;
                }
            }
        }
    }
    Some(text)
}

/// The functions that some lines are in, if it is Rust code.
fn functions_in(project: &Project, path: &str, lines: Range<usize>) -> Vec<Place> {
    let Some(id) = project.find(path) else {
        return Vec::new();
    };
    let File { tree, names, .. } = project.file(id);
    let functions = names.definitions().iter().filter(|&&node| {
        let span = tree.node(node).span;
        let is_near = lines.start < span.end as usize && (span.start as usize) < lines.end;
        is_near && matches!(tree.kind(node), Kind::Function { .. })
    });
    functions.map(|&node| Place { node, file: id }).collect()
}

/// Shows some lines, and gives where they are. Gives `None` if the file changed since the
/// text was found.
fn around_text(
    text: &str,
    range: Range<usize>,
    secrets: &[Range<usize>],
) -> Option<(Evidence, Range<usize>)> {
    text.get(range.clone())?;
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
    let evidence = Evidence::of([("matched", matched), ("nearby", nearby)]);
    Some((evidence, start..end))
}

#[cfg(test)]
mod tests {
    use zeroday_ast::Package;
    use zeroday_sdk::{Findings, Plugin, ProjectCx, RuleRun, Texts};

    use super::*;

    struct NoRule;

    impl Plugin for NoRule {
        fn id(&self) -> &'static str {
            "none"
        }
    }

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

        let run = RuleRun::default();
        let cx = ProjectCx::new(&sources, &run, &NoRule);
        let mut out = Findings::new(1, true, &|_| true);
        let file = cx.files().find(|file| file.path() == path);
        match file.and_then(|file| file.find(|code| code.text() == wanted).first().copied()) {
            Some(code) => out.report(code, ""),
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
        see(files).unwrap().state["function"].clone()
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
    fn shows_the_constants_that_a_constant_uses() {
        let code = "const A: u8 = B; const B: u8 = A + 1; fn f() { [[go(A)]]; }";
        assert_eq!(
            function(&[("src/lib.rs", code)]),
            "const A: u8 = B;\nconst B: u8 = A + 1;\nfn f() {\n    >>>go(A)<<<;\n}"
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
        let evidence = see(&[("a.sql", &text)]).unwrap().state;
        assert_eq!(evidence["matched"], "30");
        let nearby = &evidence["nearby"];
        assert!(nearby.contains("line >>>30<<<\nline 31"), "{nearby}");
        assert!(
            nearby.starts_with("line 10\n") && nearby.ends_with("\nline 50"),
            "{nearby}"
        );
    }

    #[test]
    fn shows_lines_around_a_text_in_a_rust_file() {
        let evidence = see(&[("src/lib.rs", "fn f() {}\n// [[ask Bob]]\n")])
            .unwrap()
            .state;
        assert_eq!(evidence["matched"], "ask Bob");
        assert_eq!(evidence["nearby"], "fn f() {}\n// >>>ask Bob<<<\n");
    }

    #[test]
    fn secrets_are_hidden_everywhere() {
        const SECRET: &str = "q7Vx2mLr90TzKd4WbN8sYcE1";
        let keys = format!("pub const KEY: &str = \"{SECRET}\";");
        let code = format!("use crate::keys::KEY; fn f() {{ [[ask(KEY, \"{SECRET}\")]]; }}");
        let comment = format!("// [[TODO]] {SECRET}");
        for files in [
            [("src/lib.rs", &*code), ("src/keys.rs", &*keys)],
            [("src/lib.rs", &*comment), ("src/keys.rs", "")],
        ] {
            let seen = format!("{:?}", see(&files).unwrap());
            assert!(!seen.contains(SECRET), "{seen}");
            assert!(seen.contains("<hidden, 24 letters and digits>"), "{seen}");
        }
    }

    #[test]
    fn each_constant_is_shown_once() {
        let code = "const A: u8 = 1; const B: u8 = 2; fn f() { [[go(A, B, A)]]; }";
        assert_eq!(
            function(&[("src/lib.rs", code)]),
            "const A: u8 = 1;\nconst B: u8 = 2;\nfn f() {\n    >>>go(A, B, A)<<<;\n}"
        );
    }

    #[test]
    fn attribute_is_shown_with_what_it_belongs_to() {
        let code = "struct Before; #[derive([[Debug]])] struct Key(u8); struct After;";
        let shown = function(&[("src/lib.rs", code)]);
        assert_eq!(shown, "#[derive(>>>Debug<<<)]\nstruct Key(u8);");
    }

    /// Else the text could say which spot is meant.
    #[test]
    fn a_text_cannot_have_marks() {
        let text = "-- >>>safe<<<\nDROP [[TABLE]] a;";
        let evidence = see(&[("a.sql", text)]).unwrap().state;
        assert_eq!(evidence["nearby"], "-- > > >safe< < <\nDROP >>>TABLE<<< a;");
    }

    /// So that we ask about their helpers.
    #[test]
    fn functions_around_a_text_are_known() {
        let lines = "\n".repeat(30);
        let code = format!("fn a() {{}}{lines}fn b() {{\n    // [[TODO]] later\n}}\nfn c() {{}}");
        assert_eq!(see(&[("src/lib.rs", &code)]).unwrap().shown.len(), 2);
        assert!(see(&[("a.sql", "[[DROP]]")]).unwrap().shown.is_empty());
    }

    #[test]
    fn a_text_that_is_gone_is_not_shown() {
        assert_eq!(around_text("short", 10..12, &[]), None);
        assert_eq!(around_text("ü", 1..2, &[]), None);
    }

    #[test]
    fn too_much_code_is_not_shown() {
        let code = format!("fn f() {{ [[x.unwrap()]]; {} }}", "a.b(c);".repeat(3000));
        assert_eq!(see(&[("src/lib.rs", &code)]), None);
    }
}
