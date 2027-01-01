//! The variables that closures use from outside.

use std::collections::{HashMap, HashSet};

use crate::{Kind, NodeId, Tree, VariableId};

/// For each closure, `async` block and macro, the variables that it uses and that are created
/// outside of it. Macros are here because the code in a `stream!` is like a closure.
pub type FromOutside = HashMap<NodeId, Vec<VariableId>>;

/// Goes through a file once, and not once more for each closure. `variable` gives the variable that
/// a node names, and the node that creates it.
pub fn from_outside(
    tree: &Tree,
    mut variable: impl FnMut(NodeId) -> Option<(VariableId, NodeId)>,
) -> FromOutside {
    let mut found = FromOutside::new();
    let mut seen = HashSet::new();
    // For each closure, the next one around it.
    let mut outer: HashMap<NodeId, Option<NodeId>> = HashMap::new();
    // The nodes around the current one, from the outside in, and the closest closure for what is in
    // each of them. An attribute is in a closure too, but not in its span.
    let mut open: Vec<(NodeId, Option<NodeId>)> = Vec::new();
    for node in tree.nodes() {
        let parent = tree.node(node).parent;
        while let Some(&(last, _)) = open.last()
            && Some(last) != parent
        {
            open.pop();
        }
        let around = open.last().and_then(|&(_, closure)| closure);
        let kind = tree.kind(node);
        if let Kind::Closure { .. } | Kind::Async { .. } | Kind::Macro { .. } = kind {
            outer.insert(node, around);
            open.push((node, Some(node)));
            continue;
        }
        open.push((node, around));
        if let Kind::Path { .. } = kind
            && let Some((variable, created)) = variable(node)
        {
            let created = tree.node(created).span;
            // What a closure uses from outside, the one around it uses too, up to the one that
            // creates it.
            let mut next = around;
            while let Some(closure) = next
                && !tree.node(closure).span.contains(created)
                && seen.insert((closure, variable))
            {
                found.entry(closure).or_default().push(variable);
                next = outer[&closure];
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Span, TreeBuilder};

    /// In `async { a; async { a; async { a; } } }`, each block uses the same variable, but each `a`
    /// is only looked at once.
    #[test]
    fn code_in_many_closures_is_read_once() {
        const DEPTH: u32 = 100;
        let mut tree = TreeBuilder::default();
        let at = |start, end| Span { start, end };
        let size = 10 * DEPTH;
        let mut inner = None;
        for level in (0..DEPTH).rev() {
            let name = at(10 + 2 * level, 11 + 2 * level);
            let (segments, types) = (vec![name], Vec::new());
            let name = tree.add(Kind::Path { segments, types }, name);
            let around = at(9 + 2 * level, size - level);
            let body = [Some(name), inner].into_iter().flatten().collect();
            let (label, value) = (None, None);
            let body = tree.add(Kind::Block { label, body, value }, around);
            inner = Some(tree.add(Kind::Async { body }, around));
        }
        let (segments, types) = (Vec::new(), Vec::new());
        let created = tree.add(Kind::Path { segments, types }, at(0, 1));
        let items = [Some(created), inner].into_iter().flatten().collect();
        let file = tree.add(Kind::File { items }, at(0, size));
        let tree = tree.finish(file, " ".repeat(size as usize));

        let variable = VariableId(0);
        let mut asked = 0;
        let found = from_outside(&tree, |node| {
            asked += 1;
            (node != created).then_some((variable, created))
        });
        assert_eq!(asked, DEPTH + 1);
        assert_eq!(found.len(), DEPTH as usize);
        assert!(found.values().all(|used| *used == [variable]));
    }
}
