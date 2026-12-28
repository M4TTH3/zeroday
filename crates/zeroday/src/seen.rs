//! Remembers what code a finding is about, to tell if an old opinion can still be
//! right.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use sha2::{Digest, Sha256};
use zeroday_ast::{Place, Tree};
use zeroday_sdk::{Finding, Sources, Step};
use zeroday_triage::item_around;

/// Hashes of the code behind a finding. They are never written anywhere, because
/// they are made from the code with its secrets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    /// The reported code.
    pub code: String,
    /// Every function on the way to it. For plain text, the lines around it.
    pub around: String,
}

/// Collects this for each finding. Formatting and comments do not count.
pub fn seen(sources: &Sources, findings: &[(usize, Finding)]) -> Vec<Seen> {
    let mut functions: HashMap<Place, String> = HashMap::new();
    let mut opened = None;
    let mut all = Vec::new();
    for (_, finding) in findings {
        let Some(place) = finding.place() else {
            // Findings in one file come one after another.
            if opened
                .as_ref()
                .is_none_or(|(path, _)| *path != finding.path())
            {
                opened = Some((finding.path(), sources.open(finding.path())));
            }
            let file = opened.as_ref().and_then(|(_, file)| file.as_ref());
            all.push(file.map_or(Seen::default(), |file| in_text(&file.text, finding.range())));
            continue;
        };
        let tree = |place: Place| &sources.project().file(place.file).tree;
        let steps = finding.steps().iter().chain(finding.entry());
        let mut known = HashSet::new();
        let mut around = Vec::new();
        for step in steps.map(Step::place).chain([place]) {
            let node = item_around(tree(step), step.node);
            let item = Place { node, ..step };
            if known.insert(item) {
                let hash = functions.entry(item);
                around.push(hash.or_insert_with(|| hash_of(tree(item), item)).clone());
            }
        }
        let span = tree(place).node(place.node).span;
        all.push(Seen {
            code: hash(&[&tree(place).signature(span)]),
            around: hash(&around.iter().map(String::as_str).collect::<Vec<_>>()),
        });
    }
    all
}

fn hash_of(tree: &Tree, item: Place) -> String {
    let tokens = tree.tokens(tree.node(item.node).span).iter();
    let words = tokens.map(|&token| tree.text(token));
    // A comma at the end of a list comes and goes with line breaks.
    hash(&words.filter(|&word| word != ",").collect::<Vec<_>>())
}

fn in_text(text: &str, range: Range<usize>) -> Seen {
    /// How many lines count above and below, and how many bytes.
    const LINES: usize = 20;
    const BYTES: usize = 10_000;

    // The file could have changed since.
    let Some(code) = text.get(range.clone()) else {
        return Seen::default();
    };
    let first = text.floor_char_boundary(range.start.saturating_sub(BYTES));
    let last = text.ceil_char_boundary(range.end + BYTES);
    let (before, after) = (&text[first..range.start], &text[range.end..last]);
    let start = before.rmatch_indices('\n').nth(LINES);
    let end = after.match_indices('\n').nth(LINES);
    let before = &before[start.map_or(0, |(at, _)| at)..];
    let after = &after[..end.map_or(after.len(), |(at, _)| at)];
    Seen {
        code: hash(&[code]),
        around: hash(&[before, code, after]),
    }
}

/// Hashes several texts. Each length is included, so ("ab", "c") and ("a", "bc")
/// give different results.
pub fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    let bytes = hasher.finalize();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
