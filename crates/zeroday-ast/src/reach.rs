//! Which packages of a project can call which.

use std::collections::HashSet;

use crate::modules::Package;

/// What each package can use.
#[derive(Debug, Default)]
pub struct Reach {
    /// For each package its own number, and those it depends on, also through
    /// others.
    packages: Vec<HashSet<usize>>,
}

impl Reach {
    pub fn of(packages: &[Package]) -> Self {
        let depends_on = |package: &Package| {
            let names = package.dependencies.iter();
            let names = names.map(|name| package.others.get(name).unwrap_or(name));
            let names: HashSet<&str> = names.map(String::as_str).collect();
            // One from somewhere else can be replaced by ours with `[patch]`. Then ours
            // is called something like `libs/pay/pay`.
            let is_it = |other: &Package| {
                let last = other.name.rsplit('/').next().unwrap_or_default();
                names.contains(&*other.name) || names.contains(last)
            };
            let all = packages.iter().enumerate();
            all.filter(|(_, other)| is_it(other))
                .map(|(number, _)| number)
                .collect()
        };
        let direct: Vec<Vec<usize>> = packages.iter().map(depends_on).collect();
        let all_of = |start: usize| {
            let mut found = HashSet::from([start]);
            let mut todo = vec![start];
            while let Some(next) = todo.pop() {
                let new = direct[next].iter().filter(|&&other| found.insert(other));
                todo.extend(new);
            }
            found
        };
        Reach {
            packages: (0..packages.len()).map(all_of).collect(),
        }
    }

    /// Whether code in one package can call something in another one. Each is a
    /// list, because two packages can share a file. `None` is code that is in no
    /// package, and anybody could use that.
    pub fn is_open(&self, from: &[Option<usize>], to: &[Option<usize>]) -> bool {
        from.iter().any(|from| {
            to.iter().any(|to| match (from, to) {
                (&Some(from), Some(to)) => self.packages[from].contains(to),
                _ => true,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, dependencies: &[&str]) -> Package {
        Package {
            name: name.to_owned(),
            dependencies: dependencies.iter().map(|name| name.to_string()).collect(),
            ..Package::default()
        }
    }

    #[test]
    fn dependencies_go_one_way() {
        let mut tool = package("tool", &["web"]);
        tool.others.insert("web".to_owned(), "app".to_owned());
        let db = package("libs/db/db", &[]);
        let packages = [package("app", &["db", "serde"]), db, tool];
        let reach = Reach::of(&packages);
        let open = |from, to| reach.is_open(&[Some(from)], &[Some(to)]);
        assert!(open(0, 0) && open(0, 1) && open(2, 0) && open(2, 1));
        assert!(!open(0, 2) && !open(1, 0) && !open(1, 2));
        assert!(reach.is_open(&[Some(1), Some(2)], &[Some(0)]));
        assert!(reach.is_open(&[Some(1)], &[None]) && reach.is_open(&[None], &[Some(2)]));
    }

    #[test]
    fn packages_can_need_each_other_in_tests() {
        let packages = [package("a", &["b"]), package("b", &["a"])];
        let reach = Reach::of(&packages);
        assert!(reach.is_open(&[Some(0)], &[Some(1)]) && reach.is_open(&[Some(1)], &[Some(0)]));
    }
}
