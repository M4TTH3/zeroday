//! Names in library files that stand for many.

/// A name with a `..` in it, which stands for any number of parts. A `*` is exactly one.
#[derive(Debug)]
pub(super) struct Pattern(Vec<&'static str>);

impl Pattern {
    /// `None` for a full name.
    pub fn new(name: &'static str) -> Option<Self> {
        let parts: Vec<_> = name.split("::").collect();
        parts.contains(&"..").then_some(Self(parts))
    }

    pub fn fits(&self, name: &str) -> bool {
        // Most names already start or end with something else, and that is fast to see.
        let can_be = |wanted: Option<&&str>, part: &str| {
            wanted.is_some_and(|&wanted| matches!(wanted, ".." | "*") || wanted == part)
        };
        let first = name.split("::").next().unwrap_or(name);
        if !can_be(self.0.first(), first) || !can_be(self.0.last(), last_of(name)) {
            return false;
        }
        // All places in the pattern where we can be after each part of the name.
        let mut places = self.after_any(0);
        for part in name.split("::") {
            let next = places.iter().flat_map(|&at| match self.0.get(at) {
                Some(&"..") => self.after_any(at),
                Some(&wanted) if wanted == part || wanted == "*" => self.after_any(at + 1),
                _ => Vec::new(),
            });
            places = next.collect();
        }
        places.contains(&self.0.len())
    }

    /// This place, and the one after it if it is a `..`, which can also stand for nothing.
    fn after_any(&self, at: usize) -> Vec<usize> {
        match self.0.get(at) {
            Some(&"..") => vec![at, at + 1],
            _ => vec![at],
        }
    }
}

/// The last part of a name.
pub(super) fn last_of(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}
