//! Reads `#[cfg(..)]`, `#[cfg_attr(..)]` and the macros that do the same.

use tree_sitter::Node;
use zeroday_ast::{BuildCondition, Choice, ConditionId, Span};

use crate::macros::is_name;
use crate::parser::{child, is_comment};
use crate::translate::Translator;

/// Something like `all(..)` in a condition, or the whole `cfg(..)`, while we read its parts.
struct Group<'s, 't> {
    name: &'s str,
    /// What is still to read. The next one is at the end.
    parts: Vec<Vec<Node<'t>>>,
    /// What the others say. `None` for a part that is no condition, which is only so in
    /// `cfg_attr(..)`.
    read: Vec<Option<ConditionId>>,
    /// For `cfg_attr(..)`, the attributes in there.
    attributes: Option<Span>,
}

impl<'s> Translator<'s> {
    /// Notes what the attributes above some code say about when it is there.
    pub fn note_attributes(&mut self, attributes: &[Node], code: Span) {
        let mut conditions = Vec::new();
        let mut is_test = false;
        for &attribute in attributes {
            is_test |= self.is_test_attribute(attribute);
            conditions.extend(self.condition_of(attribute));
        }
        if !conditions.is_empty() {
            let condition = self.all_of(conditions);
            is_test |= self.is_only_for_tests(condition);
            self.out.choice(Choice { code, condition });
        }
        // A macro can drop the attribute, and findings in test code are not reported.
        if is_test && self.macro_level == 0 {
            self.out.mark_test(code);
        }
    }

    /// The code that an attribute such as `#![cfg(unix)]` is in, which is what it is about.
    pub fn code_around(&self, attribute: Node) -> Span {
        let around = attribute.parent().unwrap_or(attribute);
        let has_it = |outer: &Node| outer.child_by_field_name("body") == Some(around);
        match around.parent().filter(has_it) {
            Some(outer) => self.span(outer),
            None if around.kind() == "source_file" && self.macro_level == 0 => Span::WHOLE_FILE,
            None => self.span(around),
        }
    }

    /// Whether some code is only there if we build the tests. When in doubt it says no.
    fn is_only_for_tests(&self, condition: ConditionId) -> bool {
        let holds = |is_test: bool| {
            let ask = |name: Span, value: Option<Span>| {
                let is_it = value.is_none() && self.source(name) == "test";
                is_it.then_some(is_test)
            };
            self.out.holds(condition, &ask)
        };
        // Code with a `#[cfg(any())]` is not even there for tests.
        holds(false) == Some(false) && holds(true) != Some(false)
    }

    /// When the code below an attribute is there. `None` if the attribute does not say so.
    fn condition_of(&mut self, item: Node) -> Option<ConditionId> {
        let attribute = child(item, "attribute")?;
        let name = self.text(attribute.named_child(0)?);
        match attribute.child_by_field_name("arguments") {
            _ if !matches!(name, "cfg" | "cfg_attr") => None,
            Some(list) => self.condition(name, list),
            None => Some(self.unknown()),
        }
    }

    /// Reads `cfg(..)` or `cfg_attr(..)`, where `list` is the part with the brackets. This is
    /// not a function that calls itself, because somebody can put thousands of them into each
    /// other.
    fn condition(&mut self, name: &'s str, list: Node) -> Option<ConditionId> {
        let mut open = vec![self.group(name, list)];
        loop {
            let group = open.last_mut()?;
            let Some(part) = group.parts.pop() else {
                let read = open.pop()?;
                let condition = self.combine(read);
                match open.last_mut() {
                    Some(outer) => outer.read.push(condition),
                    None => return condition,
                }
                continue;
            };
            // `cfg_attr(unix, path = "unix.rs", cfg(x))` has other attributes after the first.
            let is_attribute = group.name == "cfg_attr" && !group.read.is_empty();
            let groups: &[&str] = match is_attribute {
                true => &["cfg", "cfg_attr"],
                false => &["all", "any", "not"],
            };
            if let [name, list] = part[..]
                && groups.contains(&self.text(name))
                && self.text(list).starts_with('(')
            {
                open.push(self.group(self.text(name), list));
                continue;
            }
            let read = (!is_attribute).then(|| self.option(&part));
            open.last_mut()?.read.push(read);
        }
    }

    fn group<'t>(&mut self, name: &'s str, list: Node<'t>) -> Group<'s, 't> {
        let inside = inside(list);
        let parts = inside.split(|part| part.kind() == ",");
        let attributes = parts.clone().skip(1).flatten();
        let ends = attributes.clone().next().zip(attributes.last());
        let attributes = ends.map(|(&first, &last)| Span {
            start: self.span(first).start,
            end: self.span(last).end,
        });
        let parts = parts.filter(|part| !part.is_empty());
        let mut parts: Vec<Vec<Node>> = parts.map(<[Node]>::to_vec).collect();
        parts.reverse();
        Group {
            name,
            parts,
            read: Vec::new(),
            attributes: attributes.filter(|_| name == "cfg_attr"),
        }
    }

    /// The condition that a group is, after all of its parts.
    fn combine(&mut self, group: Group) -> Option<ConditionId> {
        let mut parts = group.read.into_iter();
        let condition = match (group.name, parts.len()) {
            ("cfg", 1) => return parts.next()?,
            ("not", 1) => BuildCondition::Not(parts.next()??),
            ("all", _) => BuildCondition::All(parts.flatten().collect()),
            ("any", _) => BuildCondition::Any(parts.flatten().collect()),
            ("cfg_attr", 1..) => {
                let is_on = parts.next()??;
                if let Some(code) = group.attributes {
                    let condition = is_on;
                    self.out.choice(Choice { code, condition });
                }
                let others: Vec<ConditionId> = parts.flatten().collect();
                if others.is_empty() {
                    return None;
                }
                let is_off = self.out.condition(BuildCondition::Not(is_on));
                BuildCondition::Any(vec![is_off, self.all_of(others)])
            }
            _ => BuildCondition::Unknown,
        };
        Some(self.out.condition(condition))
    }

    /// Reads one option, such as `unix` or `feature = "web"`.
    fn option(&mut self, part: &[Node]) -> ConditionId {
        let condition = match part {
            [word] if word.kind() == "boolean_literal" => match self.text(*word) {
                "true" => BuildCondition::All(Vec::new()),
                _ => BuildCondition::Any(Vec::new()),
            },
            [name] => self
                .option_name(*name)
                .map_or(BuildCondition::Unknown, |name| BuildCondition::Option {
                    name,
                    value: None,
                }),
            [name, sign, value] if sign.kind() == "=" => {
                match (self.option_name(*name), self.plain_text(*value)) {
                    (Some(name), Some(value)) => BuildCondition::Option {
                        name,
                        value: Some(value),
                    },
                    _ => BuildCondition::Unknown,
                }
            }
            // Something like `version("1.90")`.
            _ => BuildCondition::Unknown,
        };
        self.out.condition(condition)
    }

    /// In a `macro_rules!`, a `$name` can be anything.
    fn option_name(&self, node: Node) -> Option<Span> {
        let name = self.name(node);
        is_name(self.source(name)).then_some(name)
    }

    /// The part of a text between the quotes, if it is written as it is.
    fn plain_text(&self, node: Node) -> Option<Span> {
        let Span { start, .. } = self.span(node);
        let text = self.text(node);
        let is_raw = node.kind() == "raw_string_literal";
        let is_plain = is_raw || node.kind() == "string_literal" && !text.contains('\\');
        let (first, last) = (text.find('"')? + 1, text.rfind('"')?);
        (is_plain && first <= last).then(|| Span {
            start: start + first as u32,
            end: start + last as u32,
        })
    }

    fn all_of(&mut self, conditions: Vec<ConditionId>) -> ConditionId {
        match conditions[..] {
            [only] => only,
            _ => self.out.condition(BuildCondition::All(conditions)),
        }
    }

    fn unknown(&mut self) -> ConditionId {
        self.out.condition(BuildCondition::Unknown)
    }

    /// Notes when the code in a macro such as `cfg_if!` is there.
    pub fn note_choices(&mut self, macro_name: &str, group: Node) {
        let name = macro_name.rsplit("::").next().unwrap_or_default().trim();
        match name {
            // In `if cfg!(unix) { .. }`, all of the code has to compile.
            "cfg" => {}
            _ if is_cfg_if(name) => self.note_parts(group),
            // Many projects have a macro such as `cfg_net!` for one feature. The standard
            // library has `cfg_select!`.
            _ if name.starts_with("cfg") => {
                let code = self.span(group);
                let condition = self.unknown();
                self.out.choice(Choice { code, condition });
            }
            _ => {}
        }
    }

    /// Notes for each part of a `cfg_if!` when it is there. One after an `else` also needs the
    /// conditions before it to be wrong.
    fn note_parts(&mut self, group: Node) {
        /// Each part has to look at all before it, so with thousands this takes too long.
        const MAX: usize = 50;

        let mut own = None;
        // Whether nothing before this part was chosen.
        let mut is_left = self.all_of(Vec::new());
        let mut count = 0;
        for part in inside(group) {
            if self.text(part).starts_with('[') {
                let condition = match inside(part)[..] {
                    [name, list] if self.text(name) == "cfg" => self.condition("cfg", list),
                    _ => None,
                };
                own = Some(condition.unwrap_or_else(|| self.unknown()));
            } else if self.text(part).starts_with('{') {
                let code = self.span(part);
                let condition = self.all_of(std::iter::once(is_left).chain(own).collect());
                self.out.choice(Choice { code, condition });
                let Some(own) = own.take() else {
                    continue;
                };
                count += 1;
                is_left = if count < MAX {
                    let is_wrong = self.out.condition(BuildCondition::Not(own));
                    self.all_of(vec![is_left, is_wrong])
                } else {
                    self.unknown()
                };
            }
        }
    }
}

/// Whether this macro has an `if #[cfg(..)] { .. } else { .. }` in it. The name can also be a
/// whole path, or one such as `my_cfg_if` that a project has for its own.
pub fn is_cfg_if(macro_name: &str) -> bool {
    macro_name.trim_end().ends_with("cfg_if")
}

/// What is between the brackets of a macro or attribute, without comments.
fn inside(group: Node) -> Vec<Node> {
    let mut cursor = group.walk();
    let all = group.children(&mut cursor);
    let mut parts: Vec<Node> = all.filter(|part| !is_comment(*part)).collect();
    // Broken code may have no closing bracket.
    if parts
        .last()
        .is_some_and(|last| matches!(last.kind(), ")" | "]" | "}"))
    {
        parts.pop();
    }
    if !parts.is_empty() {
        parts.remove(0);
    }
    parts
}
