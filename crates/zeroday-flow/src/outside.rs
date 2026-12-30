//! Puts together what is around each place that has a router: the address, the layers, and
//! where the server starts.

use std::collections::{BTreeMap, VecDeque};

use crate::addresses::{UNKNOWN, join};
use crate::chains::{List, Lists};
use crate::handlers::HttpMethod;
use crate::routers::{Arrow, Goal};

/// One way from a place to the outside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    /// The address around it, if there is one.
    pub address: Option<String>,
    /// Whether `/` means nothing behind this address.
    pub drops_slash: bool,
    /// The layers around it.
    pub layers: List,
    /// The methods that get through. Empty for all.
    pub methods: Vec<HttpMethod>,
    /// Where it ends. Never a spot.
    pub end: Goal,
}

/// How many ways to keep for one place. A router is rarely used more than twice.
const MAX_WAYS: usize = 100;

/// How often to look at one place again. Only a router that is put into itself in a loop
/// needs more.
const MAX_ROUNDS: usize = 100;

/// The ways from each spot. Two ways with the same address to the same server are one, and
/// a layer that only one of them has is not sure.
pub fn ways(arrows: &[Vec<Arrow>], lists: &mut Lists) -> Vec<Vec<Way>> {
    let mut before = vec![Vec::new(); arrows.len()];
    for (spot, arrows) in arrows.iter().enumerate() {
        for arrow in arrows {
            if let Goal::Spot(next) = arrow.to {
                before[next as usize].push(spot);
            }
        }
    }
    let mut found: Vec<Vec<Way>> = vec![Vec::new(); arrows.len()];
    let mut rounds = vec![0; arrows.len()];
    let mut waits = vec![true; arrows.len()];
    // The outside comes first, so that most places are only looked at once.
    let mut todo: VecDeque<usize> = from_outside(arrows).into();
    while let Some(spot) = todo.pop_front() {
        waits[spot] = false;
        if rounds[spot] > MAX_ROUNDS {
            continue;
        }
        rounds[spot] += 1;
        let mut new = together(&arrows[spot], &found, lists);
        if new.len() > MAX_WAYS || rounds[spot] > MAX_ROUNDS {
            rounds[spot] = MAX_ROUNDS + 1;
            new = one_for_all(&new, lists);
        }
        if new != found[spot] {
            found[spot] = new;
            for &spot in &before[spot] {
                if !waits[spot] {
                    waits[spot] = true;
                    todo.push_back(spot);
                }
            }
        }
    }
    found
}

/// Goes through all arrows of a spot.
fn together(arrows: &[Arrow], found: &[Vec<Way>], lists: &mut Lists) -> Vec<Way> {
    let mut all: BTreeMap<(Option<String>, bool, Vec<HttpMethod>, Goal), List> = BTreeMap::new();
    for arrow in arrows {
        let end = [Way {
            address: None,
            drops_slash: false,
            layers: 0,
            methods: Vec::new(),
            end: arrow.to,
        }];
        let ways = match arrow.to {
            Goal::Spot(next) => &found[next as usize][..],
            _ => &end,
        };
        for way in ways {
            let address = join(
                way.address.as_deref(),
                arrow.address.as_deref(),
                way.drops_slash,
            );
            let drops_slash = match arrow.address {
                Some(_) => arrow.drops_slash,
                None => way.drops_slash,
            };
            let layers = lists.join(arrow.layers, way.layers);
            let methods = match arrow.methods.is_empty() {
                true => way.methods.clone(),
                false => arrow.methods.clone(),
            };
            let others = all.entry((address, drops_slash, methods, way.end));
            others
                .and_modify(|others| *others = lists.merge(*others, layers))
                .or_insert(layers);
        }
    }
    let ways = all.into_iter();
    ways.map(|((address, drops_slash, methods, end), layers)| Way {
        address,
        drops_slash,
        layers,
        methods,
        end,
    })
    .collect()
}

/// For too many ways. Then we do not know the address.
fn one_for_all(ways: &[Way], lists: &mut Lists) -> Vec<Way> {
    let Some(first) = ways.first() else {
        return Vec::new();
    };
    let layers = ways.iter().map(|way| way.layers);
    let layers = layers.reduce(|all, layers| lists.merge(all, layers));
    let end = match first.end {
        Goal::Server(place) if ways.iter().any(|way| way.end != first.end) => Goal::Lost(place),
        end => end,
    };
    vec![Way {
        address: Some(UNKNOWN.to_owned()),
        drops_slash: true,
        layers: layers.unwrap_or_default(),
        methods: Vec::new(),
        end,
    }]
}

/// All spots, each after those that it leads to, if there is no circle.
fn from_outside(arrows: &[Vec<Arrow>]) -> Vec<usize> {
    let mut order = Vec::with_capacity(arrows.len());
    let mut seen = vec![false; arrows.len()];
    for start in 0..arrows.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut todo = vec![(start, 0)];
        while let Some((spot, next)) = todo.pop() {
            let Some(arrow) = arrows[spot].get(next) else {
                order.push(spot);
                continue;
            };
            todo.push((spot, next + 1));
            if let Goal::Spot(to) = arrow.to
                && !seen[to as usize]
            {
                seen[to as usize] = true;
                todo.push((to as usize, 0));
            }
        }
    }
    order
}
