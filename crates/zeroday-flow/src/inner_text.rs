//! Writes down what is known about a function, see [`Inner`](zeroday_ast::Inner).
//!
//! It has no numbers of variables, steps or fields, because those only say in which order things
//! were found.

use std::collections::BTreeMap;
use std::fmt::Write;

use zeroday_ast::{FileId, NodeId, Place, Project, name_in_text};

use crate::fields::{Fields, Path};
use crate::follow::{Arriving, Summary};
use crate::graph::{Action, Call, Value};
use crate::marks::{Label, Mark, Marked};
use crate::site::{Output, PassedFunction, Site, Sites};
use crate::yours::Gives;

/// What a user says about a result. Without a library file, there is nothing of it in the text.
fn only(gives: &Option<Gives>) -> String {
    let text = |gives: &Gives| format!(" only {:?} safe {}", gives.from, gives.is_safe);
    gives.as_ref().map_or(String::new(), text)
}

/// Knows how to name things.
pub struct Writer<'a> {
    project: &'a Project,
    fields: &'a Fields,
    /// The names of all fields, by their numbers.
    names: Vec<&'a str>,
    function: &'a (dyn Fn(usize) -> Place + Sync),
}

impl<'a> Writer<'a> {
    /// `function` knows the functions of the search by their numbers.
    pub fn new(
        project: &'a Project,
        fields: &'a Fields,
        function: &'a (dyn Fn(usize) -> Place + Sync),
    ) -> Self {
        let names = fields.names_by_number();
        Writer {
            project,
            fields,
            names,
            function,
        }
    }

    /// What each call in a function does.
    pub fn calls(&self, sites: &Sites) -> String {
        let name = |node| {
            self.code(Place {
                file: sites.file_id,
                node,
            })
        };
        let graph = sites.graph;
        // Some steps are in no block, because they never run.
        let steps = graph.blocks.iter().flat_map(|block| &block.steps);
        let sites_of = steps.filter_map(|&id| match &graph.step(id).action {
            Action::Call(call) => Some((graph.step(id).node, call, &sites.all()[&id])),
            _ => None,
        });
        let lines = sites_of.map(|(node, call, site)| {
            let call_text = self.call(call, &name);
            format!("{} {call_text} {}", name(node), self.site(site, &name))
        });
        // A closure can be there several times, if several calls run it.
        let mut lines: Vec<String> = lines.collect();
        lines.sort_unstable();
        lines.dedup();
        lines.join("\n")
    }

    fn call(&self, call: &Call, name: &dyn Fn(NodeId) -> String) -> String {
        let Call {
            about,
            // Which variable it is does not matter, only what is done with it later.
            to: _,
            args,
            closures,
            itself,
            is_unclear,
            changes,
            shared,
            functions,
        } = call;
        let value = |value: &Value| match *value {
            Value::Fixed(known) => format!("fixed {known:?}"),
            Value::In(_, node, path) => format!("{}{}", name(node), self.path(path)),
        };
        let mut text = format!("{about:?}");
        let args: Vec<String> = args.iter().map(value).collect();
        let _ = write!(text, " args {args:?} closures {closures:?}");
        for (number, closure) in itself {
            let _ = write!(text, " itself {number} {}", value(closure));
        }
        let _ = write!(text, " unclear {is_unclear}");
        for (what, changes) in [("changes", changes), ("shared", shared)] {
            let parts = changes.iter().map(|change| {
                let (at, part) = (self.path(change.at), self.path(change.part));
                format!("{}{at}>{part} {}", change.argument, change.is_everything)
            });
            let mut parts: Vec<String> = parts.collect();
            parts.sort_unstable();
            let _ = write!(text, " {what} {parts:?}");
        }
        for (number, function) in functions {
            let _ = write!(text, " function {number} {}", name(*function));
        }
        text
    }

    fn site(&self, site: &Site, name: &dyn Fn(NodeId) -> String) -> String {
        let Site {
            outputs,
            only_gives,
            sinks,
            checked,
            lets_through,
            passed,
            keeps_fields,
            places,
            is_shown,
            borrowed,
            keeps_commands,
            kept,
            is_unsure,
            asked,
            emptied,
            adds,
            only_adds,
        } = site;
        let mut borrowed: Vec<_> = borrowed.iter().collect();
        borrowed.sort_unstable();
        let places: Vec<String> = places.iter().map(|&place| self.path(place)).collect();
        let passed = passed.iter().map(|passed| self.passed(passed, name));
        let passed: Vec<String> = passed.collect();
        format!(
            "gives {} sinks {sinks:?} checked {checked:?} letters {lets_through:?} passed \
             {passed:?} keeps {keeps_fields} places {places:?} shown {is_shown} borrowed \
             {borrowed:?} commands {keeps_commands} kept {kept:?} unsure {is_unsure} asked \
             {asked:?} emptied {emptied:?}{}{}",
            self.outputs(outputs),
            match (adds.is_empty(), only_adds) {
                (true, _) => String::new(),
                (false, true) => format!(" adds {adds:?}"),
                (false, false) => format!(" may add {adds:?}"),
            },
            only(only_gives)
        )
    }

    fn passed(&self, passed: &PassedFunction, name: &dyn Fn(NodeId) -> String) -> String {
        let PassedFunction {
            node,
            number,
            is_sink,
            outputs,
            only_gives,
            gets,
            place,
            only_answers,
        } = passed;
        let gets = gets.as_ref().map(|gets| {
            let mut gets: Vec<_> = gets.iter().collect();
            gets.sort_unstable();
            gets
        });
        let place = place.map(|place| self.path(place));
        format!(
            "{number} {} sink {is_sink} gives {} gets {gets:?} place {place:?} answers \
             {only_answers}{}",
            name(*node),
            self.outputs(outputs),
            only(only_gives)
        )
    }

    fn outputs(&self, outputs: &[Output]) -> String {
        let own = |numbers: &[usize]| {
            let places = numbers.iter().map(|&number| (self.function)(number));
            let mut places: Vec<String> = places.map(|place| self.code(place)).collect();
            places.sort_unstable();
            places
        };
        let outputs = outputs.iter().map(|output| match output {
            Output::Own(numbers) => format!("own {:?}", own(numbers)),
            Output::Maybe(numbers) => format!("maybe {:?}", own(numbers)),
            other => format!("{other:?}"),
        });
        outputs.collect::<Vec<_>>().join(", ")
    }

    /// What goes into each call, see [`arriving`](crate::follow::arriving).
    pub fn arriving(&self, file: FileId, all: &BTreeMap<(NodeId, usize), Arriving>) -> String {
        let lines = all.iter().map(|((node, number), arriving)| {
            let Arriving {
                marks,
                is_safe,
                constant,
            } = arriving;
            let marks: Vec<String> = marks.iter().map(|mark| self.mark(mark)).collect();
            let code = self.code(Place { file, node: *node });
            format!("\n{code} gets {number} {marks:?} safe {is_safe} constant {constant:?}")
        });
        lines.collect()
    }

    /// What callers have to know about a function.
    pub fn summary(&self, summary: &Summary) -> String {
        let Summary {
            result,
            changes,
            writable,
            sinks,
            given,
            kept,
            given_away,
            checks,
            is_cut,
        } = summary;
        let mut lines = self.marks(result, |()| "result".to_owned());
        lines.extend(self.marks(changes, |input| format!("changes {input}")));
        lines.extend(self.marks(sinks, |(input, place)| {
            format!("sink {input} {}", self.code(place))
        }));
        lines.extend(self.marks(given, |given| format!("given {given:?}")));
        for (ty, marks) in given_away {
            lines.extend(self.marks(marks, |()| format!("gives away {ty}")));
        }
        lines.sort_unstable();
        lines.push(format!(
            "writable {writable:?} kept {kept:?} checks {checks:?} cut {is_cut}"
        ));
        lines.join("\n")
    }

    fn marks<K: Copy + Ord, T: Clone>(
        &self,
        marks: &Marked<K, T>,
        of: impl Fn(K) -> String,
    ) -> Vec<String> {
        let marks = marks.iter();
        let marks = marks.map(|(key, mark, _)| format!("{} {}", of(key), self.mark(&mark)));
        marks.collect()
    }

    fn mark(&self, mark: &Mark) -> String {
        let &Mark { label, from, at } = mark;
        let label = match label {
            Label::Source(place) => format!("source {:?}", place.map(|place| self.code(place))),
            Label::Input(number) => format!("input {number}"),
        };
        format!("{label}{} at{}", self.path(from), self.path(at))
    }

    fn path(&self, path: Path) -> String {
        self.fields.text(path, &self.names)
    }

    fn code(&self, place: Place) -> String {
        let file = self.project.file(place.file);
        format!("{}:{}", file.path, name_in_text(&file.tree, place.node))
    }
}
