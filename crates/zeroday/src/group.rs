//! Finds places that many issues share. One look there can settle all of them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::issue::Issue;

/// With fewer issues than this, nobody needs help to see what they share.
const MIN_ISSUES: usize = 3;

/// The groups that one rule can have. The rest are small.
const MAX_GROUPS: usize = 20;

/// Issues of one rule with a common step on their routes.
#[derive(Debug, PartialEq, Serialize)]
pub struct Group {
    pub rule: &'static str,
    /// The last step that all of them share.
    pub path: String,
    pub line: usize,
    pub code: String,
    /// The IDs of the issues.
    pub issues: Vec<String>,
}

/// Puts each issue in at most one group, the largest ones first. Settled issues are
/// left out, and so are those without a route.
pub fn groups(issues: &[Issue]) -> Vec<Group> {
    let mut by_rule: BTreeMap<&str, Vec<&Issue>> = BTreeMap::new();
    let with_route = issues.iter().filter(|issue| !issue.route.is_empty());
    for issue in with_route.filter(|issue| !issue.status.is_settled()) {
        by_rule.entry(issue.rule).or_default().push(issue);
    }
    let mut groups: Vec<Group> = by_rule.into_values().flat_map(of_one_rule).collect();
    // Stable, so groups of the same size stay sorted by rule.
    groups.sort_by_key(|group| std::cmp::Reverse(group.issues.len()));
    groups
}

fn of_one_rule(issues: Vec<&Issue>) -> Vec<Group> {
    // Comparing numbers is a lot faster than comparing code.
    let mut numbers = HashMap::new();
    let mut routes: Vec<Vec<usize>> = Vec::new();
    for issue in &issues {
        let places = issue.route.iter().map(|step| {
            let next = numbers.len();
            let place = (&step.path, step.line, &step.code);
            *numbers.entry(place).or_insert(next)
        });
        routes.push(places.collect());
    }
    let mut rest: Vec<usize> = (0..issues.len()).collect();
    let mut groups = Vec::new();
    while groups.len() < MAX_GROUPS {
        let mut counts = vec![0; numbers.len()];
        for &issue in &rest {
            // A route can go through a step twice.
            let steps: BTreeSet<usize> = routes[issue].iter().copied().collect();
            steps.into_iter().for_each(|step| counts[step] += 1);
        }
        let most = counts.iter().copied().max().unwrap_or_default();
        if most < MIN_ISSUES {
            break;
        }
        let mut shared = rest.iter().filter_map(|&issue| {
            let last = routes[issue].iter().rposition(|&step| counts[step] == most);
            last.map(|last| (issue, last))
        });
        let Some((issue, last)) = shared.next() else {
            break;
        };
        let place = routes[issue][last];
        let shares_it = |&issue: &usize| routes[issue].contains(&place);
        let (inside, outside): (Vec<_>, Vec<_>) = rest.iter().copied().partition(shares_it);
        let step = &issues[issue].route[last];
        groups.push(Group {
            rule: issues[issue].rule,
            path: step.path.clone(),
            line: step.line,
            code: step.code.clone(),
            issues: inside.iter().map(|&n| issues[n].id.clone()).collect(),
        });
        rest = outside;
    }
    groups
}

#[cfg(test)]
mod tests {
    use zeroday_triage::{Answers, Status};

    use super::*;
    use crate::issue::RouteStep;
    use crate::seen::Seen;

    /// An issue whose route goes through these lines.
    fn issue(id: &str, rule: &'static str, lines: &[usize]) -> Issue {
        let route = lines.iter().map(|&line| RouteStep {
            path: "src/lib.rs".to_owned(),
            line,
            code: format!("step{line}()"),
            note: None,
        });
        Issue {
            id: id.to_owned(),
            rule,
            message: String::new(),
            why: None,
            path: "src/lib.rs".to_owned(),
            line: lines.last().copied().unwrap_or(1),
            function: String::new(),
            code: String::new(),
            status: Status::Open,
            is_new: None,
            comment: None,
            own_status: Status::Open,
            seen: Seen::default(),
            answers: Answers::new(),
            wrong_route: None,
            helpers: Vec::new(),
            route: route.collect(),
            more_uses: Vec::new(),
            evidence: None,
        }
    }

    /// The line and the issues of each group.
    fn found(issues: &[Issue]) -> Vec<(usize, String)> {
        let groups = groups(issues).into_iter();
        groups.map(|g| (g.line, g.issues.join(" "))).collect()
    }

    #[test]
    fn the_last_shared_step_is_the_one() {
        let issues = [
            issue("a", "sql", &[1, 2, 3, 10]),
            issue("b", "sql", &[1, 2, 3, 11]),
            issue("c", "sql", &[1, 5, 2, 2, 3, 12]),
        ];
        assert_eq!(found(&issues), [(3, "a b c".to_owned())]);
        assert_eq!(groups(&issues)[0].code, "step3()");
    }

    #[test]
    fn an_issue_is_in_one_group_and_large_ones_are_first() {
        let issues = [
            issue("a", "path", &[1, 20]),
            issue("b", "path", &[2, 20]),
            issue("c", "path", &[3, 20]),
            issue("d", "sql", &[1, 10]),
            issue("e", "sql", &[1, 11]),
            issue("f", "sql", &[1, 12]),
            issue("g", "sql", &[1, 30]),
            issue("h", "sql", &[4, 30]),
            issue("i", "sql", &[5, 30]),
            issue("j", "sql", &[6, 30]),
            issue("k", "sql", &[7, 30]),
        ];
        let expected = [(30, "g h i j k"), (20, "a b c"), (1, "d e f")];
        assert_eq!(
            found(&issues),
            expected.map(|(line, ids)| (line, ids.to_owned()))
        );
    }

    #[test]
    fn small_and_settled_ones_are_left_out() {
        let mut issues = vec![
            issue("a", "sql", &[1, 2]),
            issue("b", "sql", &[1, 3]),
            issue("c", "path", &[1, 4]),
            issue("d", "unwrap", &[]),
            issue("e", "unwrap", &[]),
            issue("f", "unwrap", &[]),
        ];
        assert_eq!(found(&issues), []);
        issues.push(issue("g", "sql", &[1, 5]));
        assert_eq!(found(&issues), [(1, "a b g".to_owned())]);
        issues[0].status = Status::Dismissed;
        assert_eq!(found(&issues), []);
    }

    #[test]
    fn there_is_a_limit() {
        let make = |n: usize| issue(&n.to_string(), "sql", &[n / MIN_ISSUES]);
        let issues: Vec<Issue> = (0..100 * MIN_ISSUES).map(make).collect();
        assert_eq!(groups(&issues).len(), MAX_GROUPS);
    }
}
