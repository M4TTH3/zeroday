//! Writes down everything that an [`Order`] says, see [`Inner`](crate::Inner).

use std::collections::BTreeSet;

use crate::inner::name_in_text;
use crate::order::START;
use crate::{Answer, Order, Tree};

impl Order {
    /// For each point, what can come next. A point is named by its code, by the answers that are
    /// known there, and by how the function can end there.
    ///
    /// Points without any of these are left out, because how many there are does not matter to
    /// anybody.
    pub fn text(&self, tree: &Tree) -> String {
        let names = self.names(tree);
        let mut lines = BTreeSet::new();
        for (from, name) in (0..).zip(&names) {
            if name.is_empty() {
                continue;
            }
            let mut next = BTreeSet::new();
            let mut seen = BTreeSet::new();
            let mut todo = vec![from];
            while let Some(at) = todo.pop() {
                for &to in self.next.from(at) {
                    if !seen.insert(to) {
                        continue;
                    }
                    match names[to as usize].as_str() {
                        "" => todo.push(to),
                        name => {
                            next.insert(name);
                        }
                    }
                }
            }
            let next: Vec<&str> = next.into_iter().collect();
            lines.insert(format!("{name} -> {}", next.join(" | ")));
        }
        let lines: Vec<String> = lines.into_iter().collect();
        lines.join("\n")
    }

    /// The name of each point, or an empty text.
    fn names(&self, tree: &Tree) -> Vec<String> {
        let mut parts = vec![BTreeSet::new(); self.nodes.len()];
        for (point, parts) in (0..).zip(&mut parts) {
            let own = self.answers_at(point);
            parts.extend(own.map(|(answer, is_new)| answer_text(tree, answer, is_new)));
        }
        for &(point, node, kind) in &self.exits {
            parts[point as usize].insert(format!("ends {kind:?} at {}", name_in_text(tree, node)));
        }
        let parts = parts.into_iter().map(|parts| {
            let parts = parts.iter().map(|part| format!("[{part}]"));
            parts.collect::<Vec<_>>()
        });
        let mut names: Vec<Vec<String>> = parts.collect();
        // Everybody who asks about some code finds its points in here.
        for &(node, point) in &self.points {
            names[point as usize].insert(0, name_in_text(tree, node));
        }
        names[START as usize].insert(0, "start".to_owned());
        names.iter().map(|parts| parts.join(" ")).collect()
    }
}

fn answer_text(tree: &Tree, answer: Answer, is_new: bool) -> String {
    let Answer {
        question,
        is,
        only_no_error,
    } = answer;
    let question = name_in_text(tree, question);
    format!("{question} is {is}, no error {only_no_error}, new {is_new}")
}
