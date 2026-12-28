//! Finds modules that need each other.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use rayon::prelude::*;

use crate::{FileId, Kind, Place, Project};

/// How much to look at when searching for circles. Real projects need a tiny part
/// of this.
const MAX_STEPS: usize = 20_000_000;

/// How many uses all circles together can have.
const MAX_USES: usize = 20_000;

/// A place where one module uses another.
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    /// The code.
    pub place: Place,
    /// The full name of the module it is in.
    pub from: String,
    /// The full name of the module it uses.
    pub to: String,
}

/// Circles of modules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Circles {
    /// Each one is a list of uses that ends where it started.
    pub circles: Vec<Vec<Use>>,
    /// Whether there are more, because it would take too long to find them all.
    pub is_cut: bool,
    /// How many modules there are.
    pub modules: usize,
}

/// For each module, the ones it uses, and the first place that does.
type Graph<'a> = BTreeMap<&'a str, BTreeMap<&'a str, Place>>;

impl Project {
    /// Circles of uses between the modules directly inside `parent`, such as
    /// `crate`. Test code does not count.
    ///
    /// Every pair of modules that is part of a circle is in at least one of them.
    pub fn module_circles(&self, parent: &str) -> Circles {
        let files: Vec<FileId> = self.files().map(|(id, _)| id).collect();
        let modules = self.files().flat_map(|(_, file)| {
            let inside = file.names.module_names();
            file.modules.iter().map(String::as_str).chain(inside)
        });
        let modules = modules.filter(|&name| self.directly_in(parent, name) == Some(name));
        let modules: HashSet<&str> = modules.collect();
        let uses = files.par_iter();
        let uses = uses.map(|&file| self.module_uses(file, parent, &modules));
        let mut graph = Graph::new();
        for (from, to, place) in uses.collect::<Vec<_>>().into_iter().flatten() {
            graph.entry(to).or_default();
            graph.entry(from).or_default().entry(to).or_insert(place);
        }

        let names: Vec<&str> = graph.keys().copied().collect();
        let numbers: HashMap<&str, usize> = names.iter().copied().zip(0..).collect();
        let targets = graph.values().map(|to| to.keys().map(|to| numbers[to]));
        let targets: Vec<Vec<usize>> = targets.map(Iterator::collect).collect();
        let (circles, is_cut) = circles(&targets, MAX_STEPS);
        let as_use = |from: usize, to: usize| Use {
            place: graph[names[from]][names[to]],
            from: names[from].to_owned(),
            to: names[to].to_owned(),
        };
        let as_uses = |circle: &Vec<usize>| {
            let next = circle.iter().cycle().skip(1);
            let pairs = circle.iter().zip(next);
            pairs.map(|(&from, &to)| as_use(from, to)).collect()
        };
        // `lib.rs` and `main.rs` can have the same files, and then the same circles.
        let mut seen: HashSet<Vec<Place>> = HashSet::new();
        let circles = circles.iter().map(as_uses);
        let circles = circles.filter(|circle: &Vec<Use>| {
            let places = circle.iter().map(|usage| usage.place).collect();
            seen.insert(places)
        });
        Circles {
            circles: circles.collect(),
            is_cut,
            modules: modules.len(),
        }
    }

    /// Where a file uses the modules in `parent`, with the one that the code is in
    /// and the one it uses. `modules` has all of them.
    fn module_uses<'a>(
        &'a self,
        id: FileId,
        parent: &str,
        modules: &HashSet<&str>,
    ) -> Vec<(&'a str, &'a str, Place)> {
        let file = self.file(id);
        // `crate::Pool` can be a `pub use` of something in a module.
        let module = |name: &'a str| {
            let start = self.directly_in(parent, name);
            start.filter(|start| modules.contains(start))
        };
        let of_file: BTreeSet<&str> = file.modules.iter().filter_map(|m| module(m)).collect();
        let mut uses = Vec::new();
        for node in file.tree.inside(file.tree.root()) {
            let is_name = matches!(
                file.tree.kind(node),
                Kind::Import { .. } | Kind::Path { .. } | Kind::NamedType { .. }
            );
            if !is_name || file.is_test(node) {
                continue;
            }
            let names = &file.names;
            let written = names.written(node);
            let mut used: BTreeSet<&str> = written.filter_map(|w| module(w.name)).collect();
            // If a module passes on something from another one, only the one that the
            // code names counts.
            if used.is_empty() {
                let brought = names.brings.get(&node).into_iter().flatten();
                let all = brought
                    .chain(names.certain(node))
                    .chain(names.globals(node));
                used = all.filter_map(|name| module(name)).collect();
            }
            if used.is_empty() {
                continue;
            }
            let inner = names.module_at(&file.tree, node);
            let inner = inner.and_then(|index| module(names.module_name(index)));
            let from: BTreeSet<&str> = of_file.iter().copied().chain(inner).collect();
            // A file can be part of `lib.rs` and of `main.rs`. Then it uses the
            // modules of the same one.
            let is_near = |from: &str, to: &str| parent_of(from) == parent_of(to);
            let has_near = from
                .iter()
                .any(|from| used.iter().any(|to| is_near(from, to)));
            let place = Place { file: id, node };
            for to in used {
                let from = from.iter().copied().filter(|&from| from != to);
                let mut from = from
                    .filter(|from| !has_near || is_near(from, to))
                    .peekable();
                if from.peek().is_some() && self.is_use(place, to) {
                    uses.extend(from.map(|from| (from, to, place)));
                }
            }
        }
        uses
    }
}

fn parent_of(module: &str) -> &str {
    module.rsplit_once("::").map_or("", |(parent, _)| parent)
}

/// Finds circles in a graph, where `targets` has what each number leads to. For
/// each step that is part of a circle, it gives the shortest one. A circle starts
/// at its lowest number. Also says if it stopped early.
fn circles(targets: &[Vec<usize>], max_steps: usize) -> (BTreeSet<Vec<usize>>, bool) {
    let mut group_of = vec![0; targets.len()];
    for (number, group) in groups(targets).iter().enumerate() {
        for &member in group {
            group_of[member] = number;
        }
    }
    let mut circles = BTreeSet::new();
    let (mut steps, mut uses) = (0, 0);
    for (from, nexts) in targets.iter().enumerate() {
        for &to in nexts.iter().filter(|&&to| group_of[to] == group_of[from]) {
            // The shortest way back.
            let mut before: HashMap<usize, usize> = HashMap::from([(to, to)]);
            let mut todo = VecDeque::from([to]);
            while let Some(place) = todo.pop_front()
                && !before.contains_key(&from)
            {
                steps += targets[place].len();
                for &next in targets[place]
                    .iter()
                    .filter(|&&n| group_of[n] == group_of[from])
                {
                    before.entry(next).or_insert_with(|| {
                        todo.push_back(next);
                        place
                    });
                }
            }
            let mut circle = vec![from];
            while let Some(&last) = circle.last()
                && last != to
            {
                circle.push(before[&last]);
            }
            circle.reverse();
            let lowest = circle.iter().enumerate().min_by_key(|(_, number)| **number);
            let start = lowest.map_or(0, |(at, _)| at);
            circle.rotate_left(start);
            uses += circle.len();
            if steps > max_steps || uses > MAX_USES {
                return (circles, true);
            }
            circles.insert(circle);
        }
    }
    (circles, false)
}

/// Puts numbers that can reach each other in one group. `targets` has what each one
/// leads to. A group comes after all others it leads to, and most in it come after
/// those they lead to. This is Tarjan's algorithm, without calling itself.
pub fn groups(targets: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const NONE: usize = usize::MAX;
    let count = targets.len();
    let mut order = vec![NONE; count];
    let mut lowest = vec![0; count];
    let mut is_done = vec![false; count];
    let mut groups = Vec::new();
    let mut open = Vec::new();
    let mut next = 0;
    for root in 0..count {
        let mut work = vec![(root, 0)];
        while let Some((member, step)) = work.pop() {
            if step == 0 {
                if order[member] != NONE {
                    continue;
                }
                (order[member], lowest[member]) = (next, next);
                next += 1;
                open.push(member);
            }
            if step > 0 {
                let child = targets[member][step - 1];
                if !is_done[child] {
                    lowest[member] = lowest[member].min(lowest[child]);
                }
            }
            if let Some(&child) = targets[member].get(step) {
                work.push((member, step + 1));
                if order[child] == NONE {
                    work.push((child, 0));
                }
            } else if lowest[member] == order[member] {
                let start = open.iter().rposition(|&other| other == member);
                let mut group = open.split_off(start.unwrap_or_default());
                group.iter().for_each(|&other| is_done[other] = true);
                group.reverse();
                groups.push(group);
            }
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(targets: &[&[usize]]) -> Vec<Vec<usize>> {
        let targets: Vec<Vec<usize>> = targets.iter().map(|to| to.to_vec()).collect();
        let (circles, is_cut) = circles(&targets, 1_000);
        assert!(!is_cut);
        circles.into_iter().collect()
    }

    #[test]
    fn each_step_of_a_circle_is_in_one() {
        assert_eq!(found(&[&[1], &[2], &[]]), Vec::<Vec<usize>>::new());
        assert_eq!(found(&[&[1], &[0]]), [[0, 1]]);
        assert_eq!(found(&[&[1], &[2], &[0]]), [[0, 1, 2]]);
        // A short circle inside a longer one, and a step out of both.
        let both = found(&[&[1, 3], &[0, 2], &[0], &[]]);
        assert_eq!(both, [vec![0, 1], vec![0, 1, 2]]);
        // Two circles with a step between them.
        assert_eq!(found(&[&[1], &[0, 2], &[3], &[2]]), [[0, 1], [2, 3]]);
    }

    #[test]
    fn long_circles_do_not_fill_the_memory() {
        let count = 1_000;
        let next = |n: usize| vec![(n + 1) % count, (n + 2) % count];
        let targets: Vec<_> = (0..count).map(next).collect();
        let (circles, is_cut) = circles(&targets, MAX_STEPS);
        assert!(is_cut && circles.iter().map(Vec::len).sum::<usize>() <= MAX_USES);
    }

    #[test]
    fn a_huge_graph_does_not_take_forever() {
        let all: Vec<usize> = (0..2_000).collect();
        let targets = vec![all; 2_000];
        assert!(circles(&targets, 100_000).1);
    }
}
