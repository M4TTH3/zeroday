//! The comments and docs above some code.

use crate::{NodeId, Span, Tree};

impl Tree {
    /// The docs above some code, such as each `/// ..`, from top to bottom. A `#[doc = ".."]` is
    /// an attribute, so it is not in here.
    pub fn docs_above(&self, item: NodeId) -> Vec<Span> {
        let mut found = self.comments_above(item, true);
        found.retain(|&comment| is_docs(self.text(comment), ["///", "/**"]));
        found
    }

    /// The comments that end right before some code with its attributes, and those between the
    /// attributes, from top to bottom. An empty line only ends them if they are no docs.
    pub fn comments_above(&self, item: NodeId, only_docs: bool) -> Vec<Span> {
        let all = self.comments();
        let mut start = self.with_attributes(item).start;
        let count = all.partition_point(|comment| comment.start < start);
        let mut found = Vec::new();
        for &comment in all[..count].iter().rev() {
            if comment.end > start {
                break;
            }
            let between = &self.source()[comment.end as usize..start as usize];
            // The comment can have the end of its line in it.
            let has_line = self.text(comment).ends_with('\n');
            let lines = between.matches('\n').count() + usize::from(has_line);
            let is_close = between.trim().is_empty() && (only_docs || lines < 2);
            // At the end of a line, docs are still about what comes next.
            let is_about_this =
                || is_docs(self.text(comment), ["///", "/**"]) || self.is_first_in_line(comment);
            if !is_close || !is_about_this() {
                break;
            }
            found.push(comment);
            start = comment.start;
        }
        found.reverse();
        // Comments can also be between the attributes, or between them and the code.
        let end = self.node(item).span.start;
        let inside = all[count..].iter().take_while(|comment| comment.end <= end);
        found.extend(inside);
        found
    }

    /// Whether nothing but a comment is before this in its line. Otherwise it is about that.
    fn is_first_in_line(&self, comment: Span) -> bool {
        let line = self.line_starts()[self.line(comment.start) - 1];
        // Only what the parser read counts, so this is also fast in a very long line.
        let before = Span {
            start: line,
            end: comment.start,
        };
        self.tokens(before).is_empty()
    }
}

/// Whether a comment is a part of the docs, by how those start. `////` is not.
pub fn is_docs(comment: &str, starts: [&str; 2]) -> bool {
    starts.iter().any(|start| comment.starts_with(start))
        && !["////", "/***"]
            .iter()
            .any(|other| comment.starts_with(other))
}
