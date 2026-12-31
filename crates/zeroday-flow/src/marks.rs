//! Which parts of which variables are untrusted, and where that comes from.

use std::collections::BTreeMap;

use zeroday_ast::Place;

use crate::fields::{Fields, Meeting, Path};

/// Where marked data comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Label {
    /// Something that a rule calls untrusted. It only says where that is if the rule wants to
    /// know every source, because it takes longer to tell them apart.
    Source(Option<Place>),
    /// An input of the function, by number.
    Input(u32),
}

impl Default for Label {
    fn default() -> Self {
        Label::Source(None)
    }
}

/// Says that a part of a value is untrusted, with everything in there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mark {
    pub label: Label,
    /// The part of the input that it comes from.
    pub from: Path,
    /// The part that is untrusted.
    pub at: Path,
}

impl Mark {
    /// Comes after all others when they are sorted.
    const LAST: Mark = Mark {
        label: Label::Input(u32::MAX),
        from: Path::LAST,
        at: Path::LAST,
    };

    /// For a whole value.
    pub fn new(label: Label) -> Self {
        Mark {
            label,
            ..Mark::default()
        }
    }

    /// The same for somebody who only reads a part of the value. `None` if this is about
    /// another one.
    pub fn read(self, part: Path, fields: &Fields) -> Option<Mark> {
        let Meeting::Together(rest, beyond) = fields.meet(self.at, part) else {
            return None;
        };
        if !self.is_also_about(beyond) {
            return None;
        }
        let mark = Mark {
            at: rest,
            ..self.beyond(beyond)
        };
        // If we do not know what this is about, that is so for the input too.
        Some(if rest.is_vague() { mark.vague() } else { mark })
    }

    /// The same after it becomes a part of something else.
    pub fn inside(self, part: Path) -> Mark {
        Mark {
            at: part.then(self.at).all_of_it(),
            ..self
        }
    }

    /// The same for a value that is made of this one, but can look different.
    ///
    /// If it is in the error of a `Result`, it still is. Most of what is made of one gives the
    /// error too, as `try_join_all(all)` does.
    pub fn vague(self) -> Mark {
        Mark {
            at: match self.at.is_error() {
                true => Path::ERROR,
                false => Path::WHOLE,
            },
            ..self.beyond(Path::VAGUE)
        }
    }

    /// The same after somebody wrote the value into a text. That has no error by itself.
    pub fn in_a_text(self) -> Mark {
        match self.at.is_error() {
            true => Mark {
                at: Path::WHOLE,
                ..self
            },
            false => self,
        }
    }

    /// The same for a function that only gets what is in this, and cannot call anything that
    /// it holds.
    pub fn uncalled(self, fields: &Fields) -> Option<Mark> {
        self.read(Path::UNCALLED, fields)
    }

    /// The same for what comes out if somebody calls this.
    pub fn answered(self) -> Mark {
        self.beyond(Path::ANSWER)
    }

    /// Whether what is said about a value is also so for this part of it. That is not so for the
    /// error, since `load(name)?` does not put the `name` into it. But what a caller gives to a
    /// function can have one.
    fn is_also_about(self, part: Path) -> bool {
        let is_given = matches!(self.label, Label::Input(_)) && !self.from.is_vague();
        !part.is_error() || is_given
    }

    /// The same for a part of what it comes from.
    fn beyond(self, part: Path) -> Mark {
        match self.label {
            Label::Source(_) => self,
            Label::Input(_) => Mark {
                from: self.from.then(part),
                ..self
            },
        }
    }

    /// Whether the other one says nothing new.
    pub fn covers(self, other: Mark, fields: &Fields) -> bool {
        self.label == other.label
            && match fields.meet(self.at, other.at) {
                Meeting::Together(Path::WHOLE, beyond) if self.is_also_about(beyond) => {
                    let from = self.beyond(beyond).from;
                    fields.is_in(other.from, from)
                }
                _ => false,
            }
    }

    /// Says the same with less detail, so it is about more.
    fn shortened(self, from: usize, at: usize) -> Mark {
        // Without its first part, the error would be the data.
        let count = |path: Path, count: usize| count.max(usize::from(path.is_error()));
        Mark {
            from: self.from.first(count(self.from, from)),
            at: self.at.first(count(self.at, at)).all_of_it(),
            ..self
        }
    }
}

/// How much to keep of the paths `from` and `at` if there are too many marks, starting
/// with the most.
const LENGTHS: [(usize, usize); 5] = [(2, 2), (1, 2), (1, 1), (0, 1), (0, 0)];

/// The marks of several things, such as all variables at one point. Each has a `T`.
///
/// One that says nothing new is left out.
#[derive(Clone, Debug)]
pub struct Marked<K, T>(BTreeMap<(K, Mark), T>);

impl<K, T> Default for Marked<K, T> {
    fn default() -> Self {
        Marked(BTreeMap::new())
    }
}

impl<K: Copy + Ord, T: Clone> Marked<K, T> {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (K, Mark, &T)> {
        self.0.iter().map(|(&(of, mark), value)| (of, mark, value))
    }

    pub fn of(&self, of: K) -> impl Iterator<Item = (Mark, &T)> {
        let marks = self.0.range((of, Mark::default())..=(of, Mark::LAST));
        marks.map(|(&(_, mark), value)| (mark, value))
    }

    /// Leaves out the marks of all other things.
    pub fn keep(&mut self, is_wanted: impl Fn(K) -> bool) {
        self.0.retain(|&(of, _), _| is_wanted(of));
    }

    pub fn clear(&mut self, of: K) {
        let marks: Vec<Mark> = self.of(of).map(|(mark, _)| mark).collect();
        for mark in marks {
            self.0.remove(&(of, mark));
        }
    }

    /// Leaves out what is said about a part.
    pub fn clear_part(&mut self, of: K, part: Path, fields: &Fields) {
        let marks = self.of(of).map(|(mark, _)| mark);
        let is_in_it = |mark: &Mark| {
            let meeting = fields.meet(mark.at, part);
            matches!(meeting, Meeting::Together(_, Path::WHOLE))
        };
        let marks: Vec<Mark> = marks.filter(is_in_it).collect();
        for mark in marks {
            self.0.remove(&(of, mark));
        }
    }

    /// Whether both have the same marks.
    pub fn is_like(&self, other: &Self) -> bool {
        self.0.keys().eq(other.0.keys())
    }

    /// The things that `other` says something else about. In a loop, that is almost
    /// nothing, so this is much faster than [`Marked::put`] for each mark.
    pub fn changed_in(&self, other: &Self) -> Vec<K>
    where
        T: PartialEq,
    {
        let mut changed: Vec<K> = Vec::new();
        let mut own = self.0.iter().peekable();
        for (key, value) in &other.0 {
            while own.next_if(|(known, _)| *known < key).is_some() {}
            let is_known = own.peek() == Some(&(key, value));
            if !is_known && changed.last() != Some(&key.0) {
                changed.push(key.0);
            }
        }
        changed
    }

    /// Makes sure that there are not more than `max`. Loses detail first. If that is not
    /// enough, it leaves out the ones with the greatest `length` and says so.
    pub fn limit(&mut self, max: usize, fields: &Fields, length: fn(&T) -> usize) -> bool {
        for (from, at) in LENGTHS {
            if self.len() <= max {
                return false;
            }
            for ((of, mark), value) in std::mem::take(&mut self.0) {
                self.put(of, mark.shortened(from, at), value, fields);
            }
        }
        if self.len() <= max {
            return false;
        }
        let mut all: Vec<_> = std::mem::take(&mut self.0).into_iter().collect();
        all.sort_by_key(|(_, value)| length(value));
        all.truncate(max);
        self.0.extend(all);
        true
    }

    /// Changes what belongs to a mark.
    pub fn set(&mut self, of: K, mark: Mark, value: T) {
        self.0.insert((of, mark), value);
    }

    /// Adds a mark. If one already says that, this gives that one and what belongs to it.
    pub fn put(&mut self, of: K, mark: Mark, value: T, fields: &Fields) -> Option<(Mark, T)> {
        /// With more parts from one place, we stop telling them apart. Otherwise there
        /// are as many as pairs of fields.
        const MAX: usize = 20;

        // Mostly it is exactly the same one.
        if let Some(known) = self.0.get(&(of, mark)) {
            return Some((mark, known.clone()));
        }
        let first = Mark::new(mark.label);
        let last = Mark {
            label: mark.label,
            ..Mark::LAST
        };
        let same = self.0.range((of, first)..=(of, last));
        let mut count = 0;
        let mut old = Vec::new();
        for (&(_, other), known) in same {
            if other.covers(mark, fields) {
                return Some((other, known.clone()));
            }
            match mark.covers(other, fields) {
                true => old.push(other),
                false => count += 1,
            }
        }
        for old in old {
            self.0.remove(&(of, old));
        }
        self.0.insert((of, mark), value);
        if count < MAX {
            return None;
        }
        let same = self.0.range((of, first)..=(of, last));
        let kept: Vec<(Mark, T)> = same.map(|(&(_, mark), v)| (mark, v.clone())).collect();
        for (mark, _) in &kept {
            self.0.remove(&(of, *mark));
        }
        let kept = in_groups(kept, MAX / 2, fields);
        let kept = kept.into_iter();
        self.0.extend(kept.map(|(mark, value)| ((of, mark), value)));
        None
    }
}

/// Says the same with fewer marks, by telling fewer parts apart.
///
/// The parts that have the most in common become one first. So if a program sets many fields of
/// `app.settings`, all of `app.settings` counts, but the rest of `app` does not.
fn in_groups<T: Clone>(mut all: Vec<(Mark, T)>, max: usize, fields: &Fields) -> Vec<(Mark, T)> {
    for (from, at) in LENGTHS {
        while all.len() > max {
            let mut groups: BTreeMap<Mark, usize> = BTreeMap::new();
            for (mark, _) in &all {
                *groups.entry(mark.shortened(from, at)).or_default() += 1;
            }
            let largest = groups.into_iter().max_by_key(|&(_, count)| count);
            let Some((group, 2..)) = largest else {
                break;
            };
            let is_in_it = |mark: Mark| mark.shortened(from, at) == group;
            let Some(first) = all.iter().position(|&(mark, _)| is_in_it(mark)) else {
                break;
            };
            let value = all[first].1.clone();
            all.retain(|&(mark, _)| !is_in_it(mark) && !group.covers(mark, fields));
            if !all.iter().any(|(mark, _)| mark.covers(group, fields)) {
                all.push((group, value));
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use zeroday_ast::Project;

    use super::*;

    /// The fields of a struct with `f0`, `f1` and so on.
    fn fields(count: usize) -> Fields {
        let parts: String = (0..count).map(|n| format!("f{n}: T, ")).collect();
        let tree = zeroday_rust::read(format!("struct S {{ {parts} }}"));
        Fields::of(&Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            Vec::new(),
        ))
    }

    /// Data from the part `from` of the first input, in the part `at`.
    fn mark(from: Path, at: Path) -> Mark {
        Mark {
            label: Label::Input(0),
            from,
            at,
        }
    }

    #[test]
    fn a_reader_only_gets_its_part() {
        let fields = fields(3);
        let [a, b, c] = ["f0", "f1", "f2"].map(|name| fields.part(name));
        let copied = mark(a, b);
        assert_eq!(copied.read(b, &fields), Some(mark(a, Path::WHOLE)));
        assert_eq!(
            copied.read(b.then(c), &fields),
            Some(mark(a.then(c), Path::WHOLE))
        );
        assert_eq!(copied.read(Path::WHOLE, &fields), Some(copied));
        assert_eq!(copied.read(a, &fields), None);
    }

    #[test]
    fn a_mark_that_says_nothing_new_is_left_out() {
        let fields = fields(2);
        let part = fields.part("f0");
        let mut marks = Marked::default();
        assert_eq!(marks.put(1, mark(part, part), 'a', &fields), None);
        // The whole input is in the whole value, so each part is where it was.
        assert_eq!(
            marks.put(1, mark(Path::WHOLE, Path::WHOLE), 'b', &fields),
            None
        );
        let whole = mark(Path::WHOLE, Path::WHOLE);
        let known = marks.put(1, mark(part, part), 'c', &fields);
        assert_eq!(known, Some((whole, 'b')));
        assert_eq!(marks.len(), 1);
        // One part in the whole value is something else.
        assert_eq!(marks.put(1, mark(part, Path::WHOLE), 'd', &fields), None);
        assert_eq!(marks.len(), 2);
    }

    /// Not even `format!("{result:?}")` is about both without a mark for each.
    #[test]
    fn the_whole_value_does_not_say_what_the_error_is() {
        let fields = fields(1);
        let source = Mark {
            label: Label::Source(None),
            ..mark(Path::WHOLE, Path::WHOLE)
        };
        assert_eq!(source.read(Path::ERROR, &fields), None);
        let error = Mark {
            at: Path::ERROR,
            ..source
        };
        assert_eq!(error.read(Path::ERROR, &fields), Some(source));
        assert_eq!(error.read(Path::FINE, &fields), None);
        assert_eq!(error.in_a_text(), source);
        let mut marks = Marked::default();
        assert_eq!(marks.put(1, source, 'a', &fields), None);
        assert_eq!(marks.put(1, error, 'b', &fields), None);
        assert_eq!(marks.len(), 2);
    }

    /// What is left without the functions says less than the whole value.
    #[test]
    fn a_mark_without_the_functions_is_new() {
        let fields = fields(1);
        let all = Mark::new(Label::default());
        let uncalled = all.inside(Path::UNCALLED);
        assert!(all.covers(uncalled, &fields));
        assert!(!uncalled.covers(all, &fields));
    }

    /// Many fields of `f0.f1` become one, and nothing is said about the rest of `f0`.
    #[test]
    fn parts_that_have_much_in_common_become_one_first() {
        let fields = fields(100);
        let part = |number: usize| fields.part(&format!("f{number}"));
        let settings = part(0).then(part(1));
        let alone = [part(0).then(part(2)), part(3), part(4).then(part(5))];
        let many = (10..60).map(|number| settings.then(part(number)));
        let mut marks = Marked::default();
        for at in alone.into_iter().chain(many) {
            marks.put((), mark(Path::WHOLE, at), 'a', &fields);
        }
        let has = |at: Path| {
            let mut all = marks.of(());
            all.any(|(mark, _)| mark.read(at, &fields).is_some())
        };
        assert!(marks.len() <= 20);
        assert!(alone.into_iter().all(has) && has(settings.then(part(59))));
        let others = [part(0).then(part(70)), part(4).then(part(70)), part(70)];
        assert!(!others.into_iter().any(has));
    }

    #[test]
    fn many_marks_lose_detail_and_not_data() {
        let fields = fields(100);
        let parts: Vec<Path> = (0..100).map(|n| fields.part(&format!("f{n}"))).collect();
        let mut marks = Marked::default();
        for (number, &part) in parts.iter().enumerate() {
            marks.put((), mark(part, parts[99 - number]), number, &fields);
        }
        assert!(marks.len() <= 20);
        for &part in &parts {
            assert!(
                marks
                    .of(())
                    .any(|(mark, _)| mark.read(part, &fields).is_some())
            );
        }
        let mut many = Marked::default();
        for number in 0..100 {
            many.put(number, mark(parts[0], parts[1]), 100 - number, &fields);
        }
        // The ones with the shortest way are kept.
        assert!(many.limit(10, &fields, |&length| length));
        assert!(many.iter().map(|(number, ..)| number).eq(90..100));
    }
}
