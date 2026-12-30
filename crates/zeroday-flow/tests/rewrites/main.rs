//! Writes small programs in many other ways that mean the same, and checks that the answer
//! stays the same. A new way to write something goes into `frames.rs`, and a new thing to
//! find or not to find into `seeds.rs`.

mod compile;
mod frames;
mod known;
mod programs;
mod seeds;
#[path = "../support/mod.rs"]
mod support;

use std::collections::BTreeSet;

use programs::Program;
use rayon::prelude::*;
use support::{look, sql};

/// How many programs there are with two or three rewrites.
const SEVERAL: usize = 3_000;

/// The programs with a wrong answer.
fn wrong_ones(all: Vec<Program>) -> Vec<Program> {
    let is_wrong = |program: &Program| {
        let is_reported = !look(&sql(), &program.code).routes.is_empty();
        is_reported != program.seed.is_bug
    };
    all.into_par_iter().filter(is_wrong).collect()
}

/// A few of the programs, for a message.
fn some_of(wrong: &[&Program]) -> String {
    let texts = wrong.iter().take(5).map(|program| {
        let what = if program.seed.is_bug {
            "missed"
        } else {
            "not a bug"
        };
        let rewrites = program.rewrites.join(" + ");
        format!(
            "{what}: {} with {rewrites}\n{}\n",
            program.seed.name,
            program.own_code()
        )
    });
    texts.collect()
}

#[test]
fn one_rewrite_keeps_the_answer() {
    let wrong = wrong_ones(programs::with_one());
    let name = |program: &Program| {
        (
            program.rewrites.first().copied().unwrap_or(""),
            program.seed.name,
        )
    };
    let known: BTreeSet<_> = known::all().collect();
    let new: Vec<&Program> = wrong
        .iter()
        .filter(|one| !known.contains(&name(one)))
        .collect();
    assert!(
        new.is_empty(),
        "{} are wrong:\n{}",
        new.len(),
        some_of(&new)
    );

    let wrong: BTreeSet<_> = wrong.iter().map(name).collect();
    let right: Vec<_> = known.difference(&wrong).collect();
    assert!(
        right.is_empty(),
        "these work now, so take them out of `known.rs`: {right:?}"
    );
}

#[test]
fn several_rewrites_keep_the_answer() {
    let mut all = programs::with_several(SEVERAL);
    all.retain(|program| {
        let is_bug = program.seed.is_bug;
        !program
            .rewrites
            .iter()
            .any(|rewrite| known::can_be_wrong(rewrite, is_bug))
    });
    assert!(all.len() > SEVERAL / 2, "only {} are left", all.len());
    let wrong = wrong_ones(all);
    let wrong: Vec<&Program> = wrong.iter().collect();
    assert!(
        wrong.is_empty(),
        "{} are wrong:\n{}",
        wrong.len(),
        some_of(&wrong)
    );
}

#[test]
fn each_name_is_there_once() {
    let rewrites: BTreeSet<_> = frames::REWRITES.iter().map(|one| one.name).collect();
    assert_eq!(rewrites.len(), frames::REWRITES.len());
    let seeds: BTreeSet<_> = seeds::SEEDS.iter().map(|one| one.name).collect();
    assert_eq!(seeds.len(), seeds::SEEDS.len());
}
