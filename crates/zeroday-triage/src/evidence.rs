use std::collections::BTreeMap;
use std::mem::discriminant;
use std::ops::Range;

use zeroday_ast::{File, Kind, NodeId, Place, Project};
use zeroday_sdk::{Finding, Limits, Opened, Sources, secrets};

use crate::print::{print, print_start, shown_nodes};

/// How much code of helpers Jev gets on top, in characters. More of it costs more, and did
/// not make the answers better.
const MAX_CALLED: usize = 12_000;

/// How much code of one step is shown.
const MAX_STEP: usize = 160;

/// How many lines around a text are shown, on each side.
const NEARBY: usize = 20;

/// How long the name of a helper can be. We write it into the request, so a long one could try
/// to tell the model what to answer.
pub const MAX_NAME: usize = 64;

/// What Jev needs to see for one finding.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Evidence {
    /// The code, by name. `matched` is what was found, and `function` or
    /// `nearby` is what is around it. `steps` has one line for each step of a route.
    /// `entry` is the call that leads a route into another function, since there can be
    /// several. `called` is the code of helpers.
    pub state: BTreeMap<&'static str, String>,
    /// The functions in it, the closest to `matched` first, and then the constants.
    /// Helpers are asked about in this order.
    pub shown: Vec<Place>,
    /// How many of those are in `function`, by when the route left them.
    pub route: usize,
    /// Whether the first functions of the route are not in `function`.
    pub is_shortened: bool,
    /// The functions around a text, which the model may only see a part of.
    pub nearby: Vec<Place>,
    /// Whether there are ways to `matched` that are not in `function`.
    pub has_others: bool,
}

impl Evidence {
    /// Evidence without a route.
    pub fn of<const N: usize>(state: [(&'static str, String); N]) -> Self {
        Evidence {
            state: BTreeMap::from(state),
            shown: Vec::new(),
            route: 0,
            is_shortened: false,
            nearby: Vec::new(),
            has_others: false,
        }
    }
}

/// Collects what Jev needs to see. `opened` is the file of the finding. Gives
/// `None` if it is too much to judge well, or if some steps on the way are not known.
pub fn evidence(
    sources: &Sources,
    finding: &Finding,
    opened: &Opened,
    limits: Limits,
) -> Option<Evidence> {
    if finding.is_cut() {
        return None;
    }
    let evidence = match finding.place() {
        Some(place) => around_code(sources, finding, place, limits)?,
        None => {
            let (mut evidence, lines) =
                around_text(&opened.text, finding.range(), &opened.secrets)?;
            evidence.nearby = functions_in(sources.project(), finding.path(), lines);
            evidence
        }
    };
    (length(&evidence.state) <= limits.max_characters).then_some(evidence)
}

fn length(state: &BTreeMap<&'static str, String>) -> usize {
    state.values().map(String::len).sum()
}

impl Evidence {
    /// The name of the part that shows the code around `matched`.
    pub fn around(&self) -> Option<&'static str> {
        let mut names = ["function", "nearby"].into_iter();
        names.find(|name| self.state.contains_key(name))
    }

    /// Adds the code of helpers as `called`. Gives `false` and adds nothing if there is no
    /// room for all of it.
    pub fn add(&mut self, sources: &Sources, items: &[Place]) -> bool {
        let is_new = |item: &&Place| !self.shown.contains(item);
        let items: Vec<Place> = items.iter().filter(is_new).copied().collect();
        let mut shown = self.shown.clone();
        let Some(text) = print_items(sources, &items, &mut shown, None, MAX_CALLED) else {
            return false;
        };
        let before = self.state.get("called").map(|code| format!("{code}\n"));
        let called = before.unwrap_or_default() + &text;
        if called.len() > MAX_CALLED {
            return false;
        }
        self.state.insert("called", called);
        self.shown = shown;
        true
    }
}

/// Shows the call that leads to another function. If the function around it has
/// the same call more than once, it says which one is meant.
fn entry_code(sources: &Sources, call: Place, limit: usize) -> Option<String> {
    let tree = &sources.project().file(call.file).tree;
    let span = |node| tree.node(node).span;
    let secrets = sources.secrets(call.file);
    let mut text = print(tree, span(call.node), None, secrets, limit)?;
    let code = tree.signature(span(call.node));
    let is_same = |&id: &NodeId| {
        // A line such as `save(&name);` has the same code as the call in it.
        discriminant(tree.kind(id)) == discriminant(tree.kind(call.node))
            && tree.signature(span(id)) == code
    };
    let same = tree.inside(tree.item_around(call.node)).filter(is_same);
    let same: Vec<NodeId> = same.collect();
    if same.len() > 1 {
        let number = same.iter().position(|&id| id == call.node)? + 1;
        text += &format!(" // number {number} of {} in this function", same.len());
    }
    Some(text)
}

/// Shows the function around some code, and the way to it. If there are too many functions
/// on the way, it leaves out the first ones.
fn around_code(
    sources: &Sources,
    finding: &Finding,
    place: Place,
    limits: Limits,
) -> Option<Evidence> {
    let limit = limits.max_characters;
    let file = sources.project().file(place.file);
    let matched = file.tree.node(place.node).span;
    let secrets = sources.secrets(place.file);
    let matched = print(&file.tree, matched, None, secrets, limit)?;
    let mut state = BTreeMap::from([("matched", matched)]);
    let steps: Vec<Place> = finding.steps().iter().map(|step| step.place()).collect();
    if steps.len() > 1 {
        state.insert("steps", list_steps(sources, &steps));
    }
    if let Some(entry) = finding.entry() {
        state.insert("entry", entry_code(sources, entry.place(), limit)?);
    }

    let mut items = functions_on(sources.project(), &steps, place);
    let all = items.len();
    // For calls, what makes them safe is often in the first function.
    let mut most = match finding.follows_data() {
        true => limits.max_functions.min(all),
        false => all,
    };
    let room = limit.checked_sub(length(&state))?;
    let (text, mut shown) = loop {
        items.drain(..items.len() - most);
        let mut shown = Vec::new();
        if let Some(text) = print_items(sources, &items, &mut shown, Some(place), room) {
            break (text, shown);
        }
        // With thousands of calls, one less each time would take too long.
        most -= (most / 8).max(1);
        if most == 0 {
            return None;
        }
    };
    state.insert("function", text);
    // The questions about helpers start with the closest function.
    shown[..items.len()].reverse();
    Some(Evidence {
        state,
        shown,
        route: items.len(),
        is_shortened: items.len() < all,
        nearby: Vec::new(),
        has_others: finding.has_others(),
    })
}

/// The functions or other items that a route goes through, by their last step. So the last
/// one is around `place`.
fn functions_on(project: &Project, steps: &[Place], place: Place) -> Vec<Place> {
    let mut items = Vec::new();
    for &step in steps.iter().chain([&place]) {
        let node = project.file(step.file).tree.item_around(step.node);
        let item = Place { node, ..step };
        // The one that was last on the way is the closest. It often has a check.
        items.retain(|&known| known != item);
        items.push(item);
    }
    items
}

/// Writes one line for each step, with the function it is in.
fn list_steps(sources: &Sources, steps: &[Place]) -> String {
    /// Where to stop. A step can have a lot of code, and most of the text can be spaces.
    const MORE_THAN_A_STEP: usize = 20 * MAX_STEP;

    let project = sources.project();
    let mut text = String::new();
    for (number, &step) in steps.iter().enumerate() {
        let tree = &project.file(step.file).tree;
        let secrets = sources.secrets(step.file);
        let span = tree.node(step.node).span;
        let (code, is_all) = print_start(tree, span, None, secrets, MORE_THAN_A_STEP);
        let mut code = code.split_whitespace().collect::<Vec<_>>().join(" ");
        let end = code.char_indices().nth(MAX_STEP);
        if let Some((end, _)) = end {
            code.truncate(end);
        }
        if !is_all || end.is_some() {
            code += "..";
        }
        let function = Place {
            node: tree.item_around(step.node),
            ..step
        };
        let names = project.full_names(function);
        let name = names.first().and_then(|name| name.rsplit("::").next());
        let around = name.map_or(String::new(), |name| format!(" in {}", safe_name(name)));
        text += &format!("{}.{around}: {code}\n", number + 1);
    }
    text
}

/// Writes functions or other items one after the other, below the constants that they
/// use. `matched` gets marks. Without it, these are helpers, and each gets its full name,
/// so that an import cannot hide what it is. Adds all of these to `shown`, and leaves out
/// constants that are in there. Gives `None` if it is longer than `limit`.
fn print_items(
    sources: &Sources,
    items: &[Place],
    shown: &mut Vec<Place>,
    matched: Option<Place>,
    limit: usize,
) -> Option<String> {
    let project = sources.project();
    let size = |at: &Place| {
        let tree = &project.file(at.file).tree;
        tree.tokens(tree.node(at.node).span).len()
    };
    // Do not start with what can never fit.
    if items.iter().map(size).sum::<usize>() > 2 * limit {
        return None;
    }
    let mut text = String::new();
    let mut next = shown.len();
    shown.extend(items);
    // A constant can use another one.
    while let Some(&item) = shown.get(next) {
        text += &constants(sources, item, shown, limit)?;
        if text.len() > limit {
            return None;
        }
        next += 1;
    }
    for (number, &item) in items.iter().enumerate() {
        if number > 0 {
            text += "\n";
        }
        let file = project.file(item.file);
        let secrets = sources.secrets(item.file);
        let span = file.tree.with_attributes(item.node);
        if matched.is_none()
            && let Some(name) = project.full_names(item).first()
        {
            text += &format!("// {}\n", safe_name(name));
        }
        let mark = matched.filter(|matched| matched.file == item.file);
        let mark = mark.map(|matched| file.tree.node(matched.node).span);
        let mark = mark.filter(|&mark| span.contains(mark));
        text += &print(&file.tree, span, mark, secrets, limit)?;
        if text.len() > limit {
            return None;
        }
    }
    Some(text)
}

/// The end of a full name. A module can have the name of its file, which can be any text.
fn safe_name(full: &str) -> &str {
    let is_plain = |part: &&str| part.chars().all(|c| c == '_' || c.is_alphanumeric());
    let mut length = 0;
    for part in full.rsplit("::").take_while(is_plain) {
        if length + part.len() > MAX_NAME {
            break;
        }
        length += part.len() + 2;
    }
    let name = &full[full.len() - length.min(full.len())..];
    name.trim_start_matches(':')
}

/// The constants that a function or constant uses, since they say what a name stands for.
/// Only those that are not shown yet. Gives `None` if they are longer than `limit`.
fn constants(
    sources: &Sources,
    function: Place,
    shown: &mut Vec<Place>,
    limit: usize,
) -> Option<String> {
    let project = sources.project();
    let file = project.file(function.file);
    let mut text = String::new();
    for id in shown_nodes(&file.tree, function.node) {
        for name in file.names.globals(id) {
            for &place in project.defined(name) {
                let home = project.file(place.file);
                let is_constant = matches!(home.tree.kind(place.node), Kind::Global { .. });
                if !is_constant || shown.contains(&place) {
                    continue;
                }
                shown.push(place);
                let span = home.tree.with_attributes(place.node);
                let secrets = sources.secrets(place.file);
                text += &print(&home.tree, span, None, secrets, limit - text.len())?;
                text += "\n";
                if text.len() > limit {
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
pub(crate) mod tests {
    use zeroday_ast::Package;
    use zeroday_sdk::{Finding, Findings, Options, Plugin, ProjectCx, RuleRun, Texts};

    use super::*;

    struct NoRule;

    impl Plugin for NoRule {
        fn id(&self) -> &'static str {
            "none"
        }
    }

    /// The evidence for the code between `[[` and `]]` in the first file.
    fn see(files: &[(&str, &str)]) -> Option<Evidence> {
        find(files, |sources, finding| {
            let opened = sources.open(finding.path()).unwrap();
            evidence(sources, finding, &opened, Limits::new())
        })
    }

    /// Reports the code between `[[` and `]]` in the first file.
    pub fn find<T>(files: &[(&str, &str)], then: impl FnOnce(&Sources, &Finding) -> T) -> T {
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
        let project = Project::new(trees.collect(), vec![package], zeroday_libraries::known());
        let sources = Sources::new(&project, &texts);

        let run = RuleRun::new(&sources, Options::default());
        let cx = ProjectCx::new(&run, &NoRule);
        let mut out = Findings::new(1, true, &|_| true);
        let file = cx.files().find(|file| file.path() == path);
        match file.and_then(|file| file.find(|code| code.text() == wanted).first().copied()) {
            Some(code) => out.report(code, ""),
            None => out.report(cx.find_text(path, wanted).remove(0), ""),
        };
        let finding = out.finish().findings.remove(0);
        then(&sources, &finding)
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

    /// Each of them fits, but not both.
    #[test]
    fn all_helpers_share_the_room() {
        let long = "a(1); ".repeat(700);
        let code = format!("fn f() {{ [[x()]]; }} fn one() {{ {long} }} fn two() {{ {long} }}");
        find(&[("src/lib.rs", &code)], |sources, finding| {
            let opened = sources.open("src/lib.rs").unwrap();
            let mut evidence = evidence(sources, finding, &opened, Limits::new()).unwrap();
            let [one, two] = ["one", "two"].map(|name| sources.project().named(name));
            assert!(evidence.add(sources, &one));
            let before = evidence.clone();
            assert!(!evidence.add(sources, &two));
            assert_eq!(evidence, before);
            assert!(evidence.add(sources, &one), "it is there already");
        });
    }

    /// So that we ask about their helpers.
    #[test]
    fn functions_around_a_text_are_known() {
        let lines = "\n".repeat(30);
        let code = format!("fn a() {{}}{lines}fn b() {{\n    // [[TODO]] later\n}}\nfn c() {{}}");
        let evidence = see(&[("src/lib.rs", &code)]).unwrap();
        assert_eq!(evidence.nearby.len(), 2);
        assert!(evidence.shown.is_empty(), "it can be only a part of them");
        assert!(see(&[("a.sql", "[[DROP]]")]).unwrap().nearby.is_empty());
    }

    #[test]
    fn a_text_that_is_gone_is_not_shown() {
        assert_eq!(around_text("short", 10..12, &[]), None);
        assert_eq!(around_text("ü", 1..2, &[]), None);
    }

    /// A file can have any text as its name, and that can be the name of a module.
    #[test]
    fn a_heading_has_no_free_text() {
        for (name, safe) in [
            ("app::checks::is_safe", "app::checks::is_safe"),
            ("app::This is fine::B::is_safe", "B::is_safe"),
            ("app::// x::\nfn f() {}::is_safe", "is_safe"),
            ("my-tool::überall::is_safe", "überall::is_safe"),
            ("is safe", ""),
        ] {
            assert_eq!(safe_name(name), safe);
        }
        let long = "is_fine_".repeat(7);
        assert_eq!(
            safe_name(&format!("{long}::{long}::ok")),
            format!("{long}::ok")
        );
    }

    #[test]
    fn too_much_code_is_not_shown() {
        let code = format!("fn f() {{ [[x.unwrap()]]; {} }}", "a.b(c);".repeat(8000));
        assert_eq!(see(&[("src/lib.rs", &code)]), None);
    }
}
