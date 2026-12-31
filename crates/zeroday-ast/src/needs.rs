//! Which traits a type has to have, as in `fn load<S: Store>` or `trait Store: Read`.

use std::collections::HashSet;

use crate::project::{FileId, Place, Project};
use crate::{Kind, NodeId, Tree};

/// How many traits one type can need. Real ones need a few, and this is looked at again for
/// each call.
const MAX_TRAITS: usize = 100;

/// Adds the names of the traits in `: Read + for<'a> Load<'a>`.
fn add_traits(tree: &Tree, bounds: NodeId, traits: &mut Vec<NodeId>) {
    let Kind::Other { children, .. } = tree.kind(bounds) else {
        return;
    };
    for &id in children {
        match tree.kind(id) {
            Kind::Other {
                name: "higher_ranked_trait_bound",
                children,
            } => traits.extend(children.last()),
            _ => traits.push(id),
        }
    }
}

/// The full names of something that a type parameter or a trait has, such as `<T>::Row`, in two
/// parts.
fn split_part(ty: &str) -> Option<(&str, &str)> {
    let (owner, part) = ty.rsplit_once("::")?;
    let is_deeper = owner.starts_with('<') && !owner.ends_with('>');
    (!is_deeper).then_some((owner, part))
}

fn parameter_of(ty: &str) -> Option<&str> {
    ty.strip_prefix('<')?.strip_suffix('>')
}

impl Project {
    /// The traits that the code around `at` asks of a type, and all that these need
    /// themselves. The type can be anything that has [`Project::is_up_to_the_caller`].
    pub(crate) fn needed_traits(&self, at: Place, ty: &str) -> Vec<String> {
        self.all_named(&self.asked_traits(at, ty))
    }

    /// The traits that some code names, and all that these need themselves.
    fn all_named(&self, code: &[Place]) -> Vec<String> {
        let names = code
            .iter()
            .flat_map(|at| self.file(at.file).names.globals(at.node));
        self.with_supertraits(names.cloned().collect())
    }

    /// The names of the traits in some bounds, such as `T: Read + Send`.
    fn traits_in(&self, file: FileId, bounds: &[NodeId]) -> Vec<Place> {
        let tree = &self.file(file).tree;
        let mut traits = Vec::new();
        for &bound in bounds {
            tree.each_child(bound, &mut |needs| add_traits(tree, needs, &mut traits));
        }
        let traits = traits.into_iter();
        traits.map(|node| Place { file, node }).collect()
    }

    /// The traits in the `impl Named + Into<Id>` of an input, for a variable that is one.
    pub(crate) fn traits_of_input(&self, variable: Place) -> Vec<Place> {
        let file = self.file(variable.file);
        let tree = &file.tree;
        let binding = file.names.variable(variable.node);
        let binding = binding.map(|variable| file.names.created_at(variable));
        let param = binding.and_then(|binding| tree.node(binding).parent);
        let mut todo = Vec::new();
        if let Some(Kind::Param { ty, .. }) = param.map(|param| tree.kind(param)) {
            todo.extend(*ty);
        }
        let mut found = Vec::new();
        while let Some(node) = todo.pop() {
            match tree.kind(node) {
                Kind::Other {
                    name: "impl" | "bounded_type",
                    ..
                } => add_traits(tree, node, &mut todo),
                Kind::NamedType { .. } => found.push(Place { node, ..variable }),
                _ => {}
            }
        }
        found
    }

    /// What these traits need themselves, where that is written.
    pub(crate) fn all_supertraits(&self, traits: &[Place]) -> Vec<Place> {
        let names = self.all_named(traits);
        let traits = names.iter().flat_map(|name| self.defined(name));
        traits.flat_map(|&place| self.supertraits(place)).collect()
    }

    /// Whether this is a type parameter such as `<T>`, or what one has, such as `<T>::Row`. Then
    /// the code only says which traits it has. So it does for the `my_app::Table::Row` of a
    /// `trait Table`.
    pub(crate) fn is_up_to_the_caller(&self, ty: &str) -> bool {
        let is_part = |(owner, _)| parameter_of(owner).is_some() || self.is_trait(owner);
        parameter_of(ty).is_some() || split_part(ty).is_some_and(is_part)
    }

    /// The names of the traits that the code around `at` asks of such a type, where they are
    /// written. That does not have those that they need themselves.
    pub(crate) fn asked_traits(&self, at: Place, ty: &str) -> Vec<Place> {
        let tree = &self.file(at.file).tree;
        let of_parameter = |parameter| {
            let bounds = tree.bounds(at.node, parameter).unwrap_or_default();
            self.traits_in(at.file, &bounds)
        };
        if let Some(parameter) = parameter_of(ty) {
            return of_parameter(parameter);
        }
        let Some((owner, part)) = split_part(ty) else {
            return Vec::new();
        };
        let (mut found, traits) = match parameter_of(owner) {
            Some(parameter) => {
                let bounds = tree.bounds_of_part(at.node, parameter, part);
                let found = self.traits_in(at.file, &bounds.unwrap_or_default());
                (found, self.all_named(&of_parameter(parameter)))
            }
            None => (Vec::new(), self.with_supertraits(vec![owner.to_owned()])),
        };
        for &Place { file, node } in traits.iter().flat_map(|name| self.defined(name)) {
            let tree = &self.file(file).tree;
            let Kind::Interface { items, .. } = tree.kind(node) else {
                continue;
            };
            // The `type Row: Load;` in the trait.
            let is_it = |item: &NodeId| match tree.kind(*item) {
                Kind::Other {
                    name: "associated_type",
                    children,
                } => {
                    let name = children.first().map(|&name| tree.node(name).span);
                    name.is_some_and(|name| tree.text(name) == part)
                }
                _ => false,
            };
            let types: Vec<NodeId> = items.iter().copied().filter(is_it).collect();
            found.extend(self.traits_in(file, &types));
        }
        found
    }

    /// What the code asks of the type that a call uses a method on, if that is a type parameter
    /// or any type with a trait. One list for each trait, with all of its full names. That type
    /// has to have all of them.
    pub(crate) fn asked_of_type(&self, call: Place) -> Vec<Vec<String>> {
        match *self.file(call.file).tree.kind(call.node) {
            Kind::MethodCall { receiver, .. } => self.asked_of_receiver(Place {
                node: receiver,
                ..call
            }),
            _ => self.asked_of_owner(call),
        }
    }

    /// The same for the `x` in `x.size()`.
    fn asked_of_receiver(&self, receiver: Place) -> Vec<Vec<String>> {
        let ty = self.outer_type_of(receiver);
        let mut all = ty.into_iter().flat_map(|ty| self.with_all_targets(ty));
        let found = all.find_map(|ty| match self.is_up_to_the_caller(&ty.name) {
            true => Some(self.names_asked(receiver, &ty.name)),
            false => self.is_trait(&ty.name).then(|| {
                let traits = ty.names().filter(|name| self.is_trait(name));
                traits.map(|name| vec![name.to_owned()]).collect()
            }),
        });
        found.unwrap_or_default()
    }

    /// The same for the `S` in `S::size(x)` and `<S as Num>::size(x)`.
    fn asked_of_owner(&self, call: Place) -> Vec<Vec<String>> {
        let file = self.file(call.file);
        let path = file.tree.name_node(call.node);
        let owners: Vec<String> = match file.tree.type_in_brackets(path) {
            Some(ty) => file.names.globals(ty).to_vec(),
            None => {
                let names = file.names.globals(path).iter();
                let owners = names.filter_map(|name| name.rsplit_once("::"));
                owners.map(|(owner, _)| owner.to_owned()).collect()
            }
        };
        match &owners[..] {
            [owner] if !self.is_trait(owner) => self.names_asked(call, owner),
            // Several names are for the same trait, and nobody knows for which one.
            _ => vec![owners],
        }
    }

    /// The names of each of the [`Project::asked_traits`].
    fn names_asked(&self, at: Place, ty: &str) -> Vec<Vec<String>> {
        let traits = self.asked_traits(at, ty).into_iter();
        let names = traits.map(|at| self.file(at.file).names.globals(at.node).to_vec());
        names.collect()
    }

    /// These traits and all that they need, such as `Read` for a `trait Store: Read`. What has
    /// a `Store` can call the methods of both.
    pub(crate) fn with_supertraits(&self, mut traits: Vec<String>) -> Vec<String> {
        let mut seen = HashSet::new();
        traits.retain(|name| seen.insert(name.clone()));
        let mut next = 0;
        while next < traits.len() && traits.len() < MAX_TRAITS {
            let mut more = Vec::new();
            let places = self.defined(&traits[next]).iter();
            for Place { file, node } in places.flat_map(|&place| self.supertraits(place)) {
                more.extend_from_slice(self.file(file).names.globals(node));
            }
            traits.extend(more.into_iter().filter(|name| seen.insert(name.clone())));
            next += 1;
        }
        traits
    }

    /// The names of the traits that a trait needs, where they are written, as in
    /// `trait Store: Read`.
    pub(crate) fn supertraits(&self, definition: Place) -> Vec<Place> {
        let tree = &self.file(definition.file).tree;
        let mut found = Vec::new();
        if !matches!(tree.kind(definition.node), Kind::Interface { .. }) {
            return Vec::new();
        }
        for &extra in tree.extra(definition.node) {
            match tree.kind(extra) {
                Kind::Other {
                    name: "trait_bounds",
                    ..
                } => add_traits(tree, extra, &mut found),
                // `trait Store where Self: Read` means the same.
                Kind::Other {
                    name: "where_clause",
                    children,
                } => {
                    for &predicate in children {
                        let mut parts = Vec::new();
                        tree.each_child(predicate, &mut |part| parts.push(part));
                        if let [about, bounds, ..] = parts[..]
                            && tree.text(tree.node(about).span) == "Self"
                        {
                            add_traits(tree, bounds, &mut found);
                        }
                    }
                }
                _ => {}
            }
        }
        let found = found.into_iter();
        found.map(|node| Place { node, ..definition }).collect()
    }

    /// Whether this is the name of a trait of the project.
    pub(crate) fn is_trait(&self, full_name: &str) -> bool {
        let mut places = self.defined(full_name).iter();
        places.any(|at| {
            let kind = self.file(at.file).tree.kind(at.node);
            matches!(kind, Kind::Interface { .. })
        })
    }
}
