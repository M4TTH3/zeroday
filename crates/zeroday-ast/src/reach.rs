//! Which packages of a project can call which.

use std::collections::HashMap;

use crate::modules::Package;

/// The largest number of packages that we look at. In a larger project, each one can
/// use all others.
const MAX_PACKAGES: usize = 4_000;

/// What each package can use.
#[derive(Debug, Default)]
pub struct Reach {
    /// For each package whether it can use each of the others, also through others.
    /// `None` if we don't know that, and then it can use all of them.
    packages: Vec<Option<Vec<bool>>>,
}

impl Reach {
    pub fn of(packages: &[Package]) -> Self {
        let count = packages.len();
        if count > MAX_PACKAGES {
            return Reach {
                packages: vec![None; count],
            };
        }
        let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
        for (number, package) in packages.iter().enumerate() {
            // One from somewhere else can be replaced by ours with `[patch]`. Then ours
            // is called something like `libs/pay/pay`.
            let last = package.name.rsplit('/').next().unwrap_or_default();
            for name in [&package.name, last, &package.published_as] {
                by_name.entry(name).or_default().push(number);
            }
        }
        let depends_on = |package: &Package| -> Vec<usize> {
            let names = package.dependencies.iter();
            let names = names.map(|name| package.others.get(name).unwrap_or(name));
            let found = names.filter_map(|name| by_name.get(name.as_str()));
            found.flatten().copied().collect()
        };
        let direct: Vec<Vec<usize>> = packages.iter().map(depends_on).collect();
        let all_of = |start: usize| {
            let mut found = vec![false; count];
            found[start] = true;
            let mut todo = vec![start];
            while let Some(next) = todo.pop() {
                if packages[next].needs_unknown {
                    return None;
                }
                for &other in &direct[next] {
                    if !std::mem::replace(&mut found[other], true) {
                        todo.push(other);
                    }
                }
            }
            Some(found)
        };
        Reach {
            packages: (0..count).map(all_of).collect(),
        }
    }

    /// Whether code in one package can call something in another one. Each is a
    /// list, because two packages can share a file. `None` is code that is in no
    /// package, and anybody could use that.
    pub fn is_open(&self, from: &[Option<usize>], to: &[Option<usize>]) -> bool {
        from.iter().any(|from| {
            to.iter().any(|to| match (from, to) {
                (&Some(from), &Some(to)) => {
                    let known = self.packages[from].as_ref();
                    known.is_none_or(|known| known[to])
                }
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
    fn a_library_can_have_another_name() {
        let mut db = package("db_core", &[]);
        db.published_as = "store".to_owned();
        let reach = Reach::of(&[package("app", &["store"]), db]);
        assert!(reach.is_open(&[Some(0)], &[Some(1)]));
    }

    #[test]
    fn what_we_do_not_know_is_open() {
        let mut db = package("db", &[]);
        db.needs_unknown = true;
        let packages = [package("app", &["db"]), db, package("tool", &[])];
        let reach = Reach::of(&packages);
        assert!(reach.is_open(&[Some(0)], &[Some(2)]) && reach.is_open(&[Some(1)], &[Some(0)]));
        assert!(!reach.is_open(&[Some(2)], &[Some(0)]));
        let many = vec![package("a", &[]); MAX_PACKAGES + 1];
        assert!(Reach::of(&many).is_open(&[Some(0)], &[Some(1)]));
    }

    #[test]
    fn packages_can_need_each_other_in_tests() {
        let packages = [package("a", &["b"]), package("b", &["a"])];
        let reach = Reach::of(&packages);
        assert!(reach.is_open(&[Some(0)], &[Some(1)]) && reach.is_open(&[Some(1)], &[Some(0)]));
    }
}
