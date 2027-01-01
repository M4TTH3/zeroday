//! Which of all the ways from a source to a sink to show.

use std::collections::BTreeMap;

use zeroday_ast::Place;

use crate::route::Trail;

/// How many ways to show. If there are more, only the shortest between each two places are
/// kept, but always at least one.
const MAX_SHOWN: usize = 1_000;

/// How many ways to keep between two places at first. This is halved until there is
/// enough room.
const MOST: usize = 1 << 14;

/// The ways that were found so far.
pub struct Ways {
    /// By where they start and end.
    found: BTreeMap<(Place, Place), Pair>,
    /// How many to keep in one pair.
    max: usize,
    /// How many to keep in all of them.
    room: usize,
    count: usize,
}

/// The ways from one source to one sink.
#[derive(Default)]
struct Pair {
    /// The shortest ones first.
    kept: Vec<Trail>,
    left_out: usize,
}

impl Pair {
    fn keep(&mut self, max: usize) {
        let before = self.kept.len();
        self.kept.truncate(max);
        self.left_out += before - self.kept.len();
    }

    fn len(&self) -> usize {
        self.kept.len() + self.left_out
    }
}

/// One way from a source to a sink.
pub struct Way {
    pub trail: Trail,
    /// How many longer ones lead from the same source to the same sink. Only the last
    /// one that is shown has that number.
    pub more: usize,
    /// Whether there are so many that this one is not shown.
    pub is_extra: bool,
}

impl Ways {
    /// `room` says how many there can be. That is for `every_way`. Without it, this only
    /// keeps those that are shown.
    pub fn new(every_way: bool, room: usize) -> Self {
        Ways {
            found: BTreeMap::new(),
            max: MOST,
            room: if every_way { room } else { MAX_SHOWN },
            count: 0,
        }
    }

    pub fn add(&mut self, trail: Trail) {
        let Some(ends) = trail.ends() else {
            return;
        };
        let pair = self.found.entry(ends).or_default();
        // If the project goes all the way itself, nobody has to guess that its users do.
        // So a pair never has both kinds.
        if let Some(known) = pair.kept.first()
            && known.is_through_field() != trail.is_through_field()
        {
            if trail.is_through_field() {
                return;
            }
            self.count -= pair.kept.len();
            *pair = Pair::default();
        }
        let before = pair.kept.len();
        let at = pair
            .kept
            .partition_point(|other| other.len() <= trail.len());
        pair.kept.insert(at, trail);
        pair.keep(self.max);
        self.count += pair.kept.len() - before;
        while self.count > self.room && self.max > 1 {
            self.max /= 2;
            for pair in self.found.values_mut() {
                pair.keep(self.max);
            }
            self.count = self.found.values().map(|pair| pair.kept.len()).sum();
        }
    }

    /// How many to show of each pair.
    fn shown(&self) -> usize {
        let count = |max: usize| -> usize {
            let pairs = self.found.values();
            pairs.map(|pair| pair.len().min(max)).sum()
        };
        let halves = std::iter::successors(Some(MOST), |max| Some(max / 2));
        let mut fitting = halves.take_while(|&max| max > 1);
        fitting.find(|&max| count(max) <= MAX_SHOWN).unwrap_or(1)
    }

    /// Gives the shortest way of each pair, then all second ones, and so on. Of the pairs, one
    /// for each sink comes first. So if somebody stops early, there is something for each place.
    pub fn sorted(self) -> Vec<Way> {
        let shown = self.shown();
        let mut all = Vec::new();
        let mut sources_of: BTreeMap<Place, usize> = BTreeMap::new();
        for (ends, pair) in self.found {
            let number = sources_of.entry(ends.1).or_default();
            *number += 1;
            let ends = (*number, ends);
            let count = pair.len();
            let last = pair.kept.len().min(shown) - 1;
            let ways = pair.kept.into_iter().enumerate();
            all.extend(ways.map(|(rank, trail)| {
                let way = Way {
                    trail,
                    more: if rank == last { count - rank - 1 } else { 0 },
                    is_extra: rank > last,
                };
                ((rank, ends), way)
            }));
        }
        all.sort_by_key(|&(order, _)| order);
        all.into_iter().map(|(_, way)| way).collect()
    }
}

#[cfg(test)]
mod tests {
    use zeroday_ast::Project;

    use super::*;
    use crate::route::Stop;

    /// Ways with this many steps, each with the numbers of its source and sink.
    fn ways(wanted: &[(usize, usize, usize)], every_way: bool, room: usize) -> Ways {
        let tree = zeroday_rust::read("fn f() { a(b, c, d, e); }".to_owned());
        let project = Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            Vec::new(),
            zeroday_libraries::known(),
        );
        let (file, read) = project.files().next().unwrap();
        let nodes = read.tree.nodes();
        let mut places: Vec<Place> = nodes.map(|node| Place { file, node }).collect();
        places.sort();
        let mut ways = Ways::new(every_way, room);
        for &(source, sink, len) in wanted {
            let step = |number: usize| (Stop::at(places[number]), None);
            let mut steps = vec![step(source)];
            steps.resize_with(len - 1, || step(0));
            steps.push(step(sink));
            ways.add(Trail::new(steps));
        }
        ways
    }

    /// The length of each way, how many more there are, and whether it is shown.
    fn sorted(ways: Ways) -> Vec<(usize, usize, bool)> {
        let ways = ways.sorted().into_iter();
        ways.map(|way| (way.trail.len(), way.more, !way.is_extra))
            .collect()
    }

    #[test]
    fn every_place_has_a_way_before_any_has_two() {
        let wanted = [(1, 2, 4), (1, 2, 3), (1, 3, 6), (1, 3, 5), (2, 3, 7)];
        let all = [3, 5, 7, 4, 6].map(|len| (len, 0, true));
        assert_eq!(sorted(ways(&wanted, false, 100)), all);
        assert_eq!(sorted(ways(&wanted, true, 100)), all);
        // With no room for all of them, the longer ones go.
        let few = sorted(ways(&wanted, true, 3));
        assert_eq!(few, [(3, 1, true), (5, 1, true), (7, 0, true)]);
        // One for each sink goes before a second source of the same sink.
        let wanted = [(1, 2, 3), (2, 2, 4), (3, 4, 5)];
        let all = [3, 5, 4].map(|len| (len, 0, true));
        assert_eq!(sorted(ways(&wanted, false, 100)), all);
    }

    #[test]
    fn of_thousands_the_shortest_are_shown() {
        // 600 between two places, 600 between two others, and one more.
        let many = (0..600).flat_map(|n| [(1, 2, 2 + n), (1, 3, 2 + n)]);
        let wanted: Vec<_> = many.chain([(2, 3, 900)]).collect();
        let shown = sorted(ways(&wanted, false, 5_000));
        assert_eq!(shown.len(), 2 * 256 + 1);
        assert!(shown.contains(&(900, 0, true)));
        assert_eq!(shown.iter().filter(|way| way.1 == 600 - 256).count(), 2);
        // Each is there if somebody needs all, and the same ones are shown.
        let all = sorted(ways(&wanted, true, 5_000));
        assert_eq!(all.len(), 1_201);
        assert_eq!(all[..shown.len()], shown);
        assert!(
            all[shown.len()..]
                .iter()
                .all(|way| *way == (way.0, 0, false))
        );
    }
}
