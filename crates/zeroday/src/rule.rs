//! A rule with its settings.

use std::collections::HashSet;

use anyhow::{Result, bail};
use zeroday_sdk::{Example, Finding, Limits, Plugin, Trust};
use zeroday_triage::Case;

/// A rule and its settings, which are read once.
pub struct Rule<'a> {
    pub plugin: &'a dyn Plugin,
    pub id: &'static str,
    pub limits: Limits,
    pub trust: Trust,
    pub examples: Vec<Example>,
    /// Whether it is about every file, whatever it says itself. Its examples have
    /// to work in any.
    pub is_everywhere: bool,
}

impl<'a> Rule<'a> {
    /// Reads the settings, and finds mistakes in them.
    pub fn read(plugin: &'a dyn Plugin) -> Result<Self> {
        let rule = Rule {
            plugin,
            id: plugin.id(),
            limits: plugin.limits(),
            trust: plugin.trust(),
            examples: plugin.examples(),
            is_everywhere: false,
        };
        let id = rule.id;
        // The ID becomes part of file names.
        if !is_rule_id(id) {
            bail!(
                "the rule ID {id:?} needs 1 to 100 lowercase letters, digits or dashes, and cannot \
                 start with a dash"
            );
        }
        if let Some(problem) = rule.limits.problem() {
            bail!("the limits of {id} are not allowed, because {problem}");
        }
        if rule.trust == Trust::Trusted && rule.bugs().next().is_none() {
            bail!("{id} is trusted, but it has no examples of real bugs");
        }
        Ok(rule)
    }

    /// Reads several rules. No two can have the same ID.
    pub fn read_all(plugins: &'a [Box<dyn Plugin>]) -> Result<Vec<Self>> {
        let mut seen = HashSet::new();
        let plugins = plugins.iter().map(|plugin| &**plugin);
        let read = |plugin: &'a dyn Plugin| {
            let rule = Rule::read(plugin)?;
            if !seen.insert(rule.id) {
                bail!("two rules have the ID {}", rule.id);
            }
            Ok(rule)
        };
        plugins.map(read).collect()
    }

    /// Whether it is about a file.
    pub fn covers(&self, path: &str) -> bool {
        self.is_everywhere || self.plugin.covers(path)
    }

    /// What the AI model needs to decide about a finding. With `trust_all`, it may dismiss it even
    /// if the rule is on trial.
    pub fn case<'f>(&self, finding: &'f Finding, trust_all: bool) -> Case<'f> {
        Case {
            finding,
            limits: self.limits,
            trust: match trust_all {
                true => Trust::Trusted,
                false => self.trust_for(finding),
            },
            is_example: false,
        }
    }

    /// Its examples of real bugs.
    pub fn bugs(&self) -> impl Iterator<Item = &Example> {
        self.examples.iter().filter(|example| example.is_bug)
    }

    /// Whether the AI model may dismiss a finding. A question that was never
    /// tried on a real bug could hide one, so that makes it a trial.
    pub fn trust_for(&self, finding: &Finding) -> Trust {
        match self.untested(finding).next() {
            Some(_) => Trust::Trial,
            None => self.trust,
        }
    }

    /// The questions of a finding that no example of a real bug tests.
    pub fn untested(&self, finding: &Finding) -> impl Iterator<Item = &'static str> {
        let names = finding.questions().iter().map(|question| question.name());
        let names: Vec<&'static str> = names.collect();
        names
            .into_iter()
            .filter(|name| self.bugs().all(|example| example.question != *name))
    }
}

/// Whether text can be the ID of a rule. It becomes part of a file name.
pub fn is_rule_id(text: &str) -> bool {
    let is_letter = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=100).contains(&text.len()) && !text.starts_with('-') && text.bytes().all(is_letter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins;

    struct Named(&'static str);

    impl Plugin for Named {
        fn id(&self) -> &'static str {
            self.0
        }

        fn trust(&self) -> Trust {
            Trust::Trusted
        }

        fn examples(&self) -> Vec<Example> {
            vec![Example::bug("tested", ""), Example::safe("untested", "")]
        }
    }

    #[test]
    fn ids_are_checked() {
        assert!(Rule::read_all(&plugins![Named("a"), Named("no-exit2")]).is_ok());
        assert!(Rule::read_all(&plugins![Named("a"), Named("a")]).is_err());
        for id in ["", "../x", "No", "a b", "-a"] {
            assert!(Rule::read(&Named(id)).is_err(), "{id}");
        }
    }

    #[test]
    fn only_tested_questions_are_trusted() {
        let rule = Rule::read(&Named("a")).unwrap();
        let trust = |names: &[&'static str]| {
            let code =
                crate::check(crate::rules::Unwrap).file("src/lib.rs", "fn f() { x.unwrap(); }");
            let mut finding = code.run().remove(0);
            for name in names {
                finding.dismiss_if_yes(name, "Is it safe?");
            }
            rule.trust_for(&finding)
        };
        assert_eq!(trust(&["tested"]), Trust::Trusted);
        assert_eq!(trust(&["tested", "untested"]), Trust::Trial);
    }
}
