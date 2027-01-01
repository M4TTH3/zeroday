//! Puts seeds and rewrites together.

use super::frames::{REWRITES, Rewrite};
use super::seeds::{HEADER, SEEDS, Seed};

pub struct Program {
    pub seed: &'static Seed,
    pub rewrites: Vec<&'static str>,
    pub code: String,
}

/// A program while the rewrites go around it one by one.
struct Draft {
    items: String,
    before: String,
    value: String,
    after: String,
    has_rest: bool,
}

impl Draft {
    /// Whether a rewrite can go around this.
    fn takes(&self, rewrite: &Rewrite, ty: &str) -> bool {
        // A function or closure that is not async cannot wait.
        let waits = self.before.contains(".await") || self.value.contains(".await");
        let can_wait = rewrite.before.contains("async");
        let goes_around = !self.has_rest && (can_wait || !waits);
        rewrite.only.is_none_or(|only| only == ty) && (goes_around || !rewrite.is_around())
    }

    fn add(&mut self, rewrite: &Rewrite, number: usize, ty: &str) {
        let fill = |part: &str| {
            let part = part.replace("$n", &number.to_string()).replace("$t", ty);
            let part = part.replace("$s", &self.before).replace("$c", &self.after);
            part.replace("$e", &self.value)
        };
        let items = fill(rewrite.items);
        let before = fill(rewrite.before);
        let after = fill(rewrite.after);
        self.value = fill(rewrite.value);
        self.items = format!("{}\n{items}", self.items);
        self.before = match rewrite.is_around() {
            true => before,
            false => format!("{}\n    {before}", self.before),
        };
        // `$c` already has all that was there.
        self.after = match rewrite.before.contains("$c") {
            true => after,
            false => format!("{after} {}", self.after),
        };
        self.has_rest |= rewrite.has_rest();
    }
}

impl Program {
    /// `None` if some of it does not go together.
    fn new(seed: &'static Seed, rewrites: &[&'static Rewrite]) -> Option<Program> {
        let mut draft = Draft {
            items: String::new(),
            before: seed.before.to_owned(),
            value: seed.start.to_owned(),
            after: "Ok(()) }".to_owned(),
            has_rest: false,
        };
        for (number, rewrite) in rewrites.iter().enumerate() {
            if !draft.takes(rewrite, seed.ty) {
                return None;
            }
            draft.add(rewrite, number, seed.ty);
        }
        let Draft {
            items,
            before,
            value,
            after,
            ..
        } = draft;
        let end = seed.end;
        let code = format!(
            "{HEADER}{items}
async fn f(Query(p): Query<Params>) -> Result<(), Fault> {{
    {before}
    let v = {value};
    let sql = {end};
    sqlx::query(&sql);
    {after}
"
        );
        let rewrites = rewrites.iter().map(|rewrite| rewrite.name).collect();
        Some(Program {
            seed,
            rewrites,
            code,
        })
    }

    /// The code without what is the same in all of them.
    pub fn own_code(&self) -> &str {
        self.code[HEADER.len()..].trim()
    }
}

/// Every seed with every rewrite, and without one.
pub fn with_one() -> Vec<Program> {
    let all = SEEDS.iter().flat_map(|seed| {
        let one = REWRITES
            .iter()
            .filter_map(move |rewrite| Program::new(seed, &[rewrite]));
        one.chain(Program::new(seed, &[]))
    });
    all.collect()
}

/// Seeds with two or three rewrites. They look random, but are the same each time.
pub fn with_several(count: usize) -> Vec<Program> {
    let mut dice = Dice(1);
    let mut all = Vec::new();
    while all.len() < count {
        let seed = dice.roll(SEEDS);
        let length = *dice.roll(&[2, 2, 3]);
        let rewrites: Vec<&Rewrite> = (0..length).map(|_| dice.roll(REWRITES)).collect();
        all.extend(Program::new(seed, &rewrites));
    }
    all
}

/// Picks things by numbers that look random. The way to make them is called SplitMix64.
struct Dice(u64);

impl Dice {
    fn roll<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        &from[((x ^ (x >> 31)) % from.len() as u64) as usize]
    }
}
