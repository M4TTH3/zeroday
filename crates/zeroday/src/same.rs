//! Puts findings together that one fix settles, as in
//! `if path.exists() { fs::remove_file(path) }`. Both are about the same `path`.

use std::collections::{HashMap, HashSet};

use zeroday_ast::{Kind, Place, Project};
use zeroday_sdk::Finding;

/// Leaves out each finding whose data gets to another one first, in the same function. The
/// first one then has the place of the other in [`Finding::more_uses`]. If the data is safe
/// there, it also is later.
///
/// Findings in a file with `except` stay as they are.
pub fn put_together(
    project: &Project,
    findings: Vec<(usize, Finding)>,
    except: &str,
) -> Vec<(usize, Finding)> {
    let routes: Vec<Vec<Place>> = findings
        .iter()
        .map(|(_, finding)| finding.steps().iter().map(|step| step.place()).collect())
        .collect();
    let can_be_part = |finding: &Finding| {
        let file = project.find(finding.path()).map(|id| project.file(id));
        let is_alone = file.is_none_or(|file| file.tree.source().contains(except));
        finding.has_one_route() && finding.follows_data() && !finding.is_cut() && !is_alone
    };
    // By the way to the data, without the place where it does harm.
    let mut by_way: HashMap<(usize, &[Place]), Vec<usize>> = HashMap::new();
    for (number, (rule, finding)) in findings.iter().enumerate() {
        if can_be_part(finding)
            && let Some((_, way)) = routes[number].split_last()
            && !way.is_empty()
        {
            by_way.entry((*rule, way)).or_default().push(number);
        }
    }
    let first = |number: usize| {
        let (rule, finding) = &findings[number];
        let route = &routes[number];
        let ways = (1..route.len()).map(|end| (*rule, &route[..end], route[end]));
        let mut ways = ways.filter(|_| can_be_part(finding));
        ways.find_map(|(rule, way, next)| {
            let mut others = by_way.get(&(rule, way))?.iter().copied();
            others.find(|&other| {
                let is_first = |&end: &Place| {
                    always_comes_first(project, end, next)
                        && has_the_same(project, way[way.len() - 1], end, next)
                };
                other != number
                    && routes[other].last().is_some_and(is_first)
                    && findings[other].1.settles(finding)
            })
        })
    };
    let first: Vec<Option<usize>> = (0..findings.len()).map(first).collect();
    let mut uses: Vec<Vec<usize>> = vec![Vec::new(); findings.len()];
    for (number, other) in first.iter().enumerate() {
        let Some(mut other) = *other else {
            continue;
        };
        // Each comes later in the code than the one before, so this has an end.
        while let Some(earlier) = first[other] {
            other = earlier;
        }
        uses[other].push(number);
    }
    let mut findings: Vec<Option<(usize, Finding)>> = findings.into_iter().map(Some).collect();
    for (number, uses) in uses.iter().enumerate() {
        let uses = uses.iter().filter_map(|&other| findings[other].take());
        let uses: Vec<Finding> = uses.map(|(_, finding)| finding).collect();
        if let Some((_, finding)) = &mut findings[number] {
            uses.iter().for_each(|other| finding.add_use(other));
        }
    }
    findings.into_iter().flatten().collect()
}

/// Whether two places use the same part of what `from` made, and not `form.name` in one of
/// them and `form.path` in the other.
fn has_the_same(project: &Project, from: Place, first: Place, second: Place) -> bool {
    let file = project.file(first.file);
    let tree = &file.tree;
    let parts = |place: Place| {
        let inside = tree.inside(place.node);
        let used = inside.filter_map(|id| Some((id, file.names.variable(id)?)));
        used.map(|(id, variable)| {
            let fields = tree
                .around(id)
                .take_while(|&id| matches!(tree.kind(id), Kind::Field { .. }));
            let whole = fields.last().unwrap_or(id);
            (variable, tree.text(tree.node(whole).span))
        })
        .collect::<HashSet<_>>()
    };
    let is_made_there = |variable| {
        let versions = file.names.each_version(variable);
        let made: Vec<_> = versions.map(|one| file.names.created_at(one)).collect();
        from.file == first.file && tree.inside(from.node).any(|id| made.contains(&id))
    };
    let (first_parts, second_parts) = (parts(first), parts(second));
    let mut others = second_parts.difference(&first_parts);
    !first_parts.is_disjoint(&second_parts) && !others.any(|&(variable, _)| is_made_there(variable))
}

/// Whether one place in a function always runs before another one, going by the blocks they
/// are in.
fn always_comes_first(project: &Project, first: Place, second: Place) -> bool {
    let tree = &project.file(first.file).tree;
    let start = |place: Place| tree.node(place.node).span.start;
    if first.file != second.file || start(first) >= start(second) {
        return false;
    }
    let is_block = |id| {
        matches!(
            tree.kind(id),
            Kind::Block { .. } | Kind::Closure { .. } | Kind::Arm { .. } | Kind::Function { .. }
        )
    };
    let block = tree.around(first.node).find(|&id| is_block(id));
    block.is_some_and(|block| tree.around(second.node).any(|id| id == block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;
    use crate::rules::PathTraversal;

    /// The line of each finding, and after a `+` those of the other places that it is for.
    fn found(body: &str) -> Vec<String> {
        let code = format!(
            "use std::fs; async fn f(Query(p): Query<P>, Query(q): Query<Q>) {{ {body} }}
            fn remove(path: &Path) {{ fs::remove_file(path); }}"
        );
        let findings = check(PathTraversal).file("src/lib.rs", &code).run();
        let findings = findings.into_iter().map(|finding| (0, finding)).collect();
        let sources = vec![("src/lib.rs".to_owned(), zeroday_rust::read(code))];
        let project = Project::new(sources, Vec::new(), zeroday_libraries::known());
        let findings = put_together(&project, findings, "zeroday:").into_iter();
        let shown = findings.map(|(_, finding)| {
            let uses = finding.more_uses().iter();
            let uses: String = uses.map(|step| format!("+{}", step.line())).collect();
            format!("{}{uses}", finding.line())
        });
        let mut shown: Vec<String> = shown.collect();
        shown.sort();
        shown
    }

    #[test]
    fn later_places_with_the_same_data_belong_to_the_first() {
        for (body, expected) in [
            ("fs::read(&p.a);\nfs::read(&p.a);", &["1+2"][..]),
            (
                "let a = p.a;\nif fs::metadata(&a).is_ok() {\nfs::read(&a); }",
                &["2+3"],
            ),
            ("let a = p.a;\nfs::read(&a);\nremove(&a);", &["2+4"]),
            // What is made from it counts too.
            (
                "let a = p.a;\nfs::read(&a);\nlet b = a.with_extension(\"b\");\nfs::write(&b, 1);",
                &["2+4"],
            ),
            (
                "let a = p.a;\nfs::read(&a);\nfs::read(&a);\nfs::read(&a);",
                &["2+3+4"],
            ),
        ] {
            assert_eq!(found(body), expected, "{body}");
        }
    }

    #[test]
    fn other_places_stay_on_their_own() {
        for (body, expected) in [
            ("fs::read(&p.a);\nfs::read(&p.b);", &["1", "2"][..]),
            ("fs::read(&p.a);\nfs::read(&q.a);", &["1", "2"]),
            (
                "let a = p.a;\nfs::read(&a.x);\nfs::read(&a.y);",
                &["2", "3"],
            ),
            ("let a = p.a;\nfs::read(&a.x);\nremove(&a.y);", &["2", "4"]),
            // The first one does not always run.
            (
                "let a = p.a;\nif q.x {\nfs::read(&a); } else {\nfs::read(&a); }",
                &["3", "4"],
            ),
            (
                "let a = p.a;\nif q.x {\nfs::read(&a); }\nfs::read(&a);",
                &["3", "4"],
            ),
            (
                "let a = p.a;\nmatch q.x {\n1 => fs::read(&a),\n_ => fs::write(&a, 1) }",
                &["3", "4"],
            ),
            // Other data gets there too.
            (
                "let mut a = p.a;\nfs::read(&a);\na = q.a;\nfs::read(&a);",
                &["2", "4"],
            ),
            // A comment is about one line.
            (
                "let a = p.a;\nfs::read(&a); // zeroday: allow(path-traversal) fine\nfs::read(&a);",
                &["2", "3"],
            ),
        ] {
            assert_eq!(found(body), expected, "{body}");
        }
    }
}
