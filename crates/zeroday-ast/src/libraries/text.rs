//! Library files as text, to see what a change of them does.

use super::{Entry, Library};

impl Library {
    /// Everything that it says, one line for each call, type or package. Web frameworks are code, and
    /// not in here.
    #[doc(hidden)]
    pub fn lines(&self) -> Vec<String> {
        let Library {
            name: _,
            language: _,
            problem: _,
            calls,
            macros,
            macros_anywhere,
            entries,
            types,
            insides,
            packages,
            frameworks: _,
            aliases,
            preludes,
        } = self;
        let mut all: Vec<String> = entries.iter().map(line).collect();
        all.extend(calls.iter().map(|call| line(&call.entry())));
        let macros = macros.iter();
        all.extend(macros.map(|one| format!("macro {}: {}", one.call, one.text)));
        let anywhere = macros_anywhere.iter();
        all.extend(anywhere.map(|(one, seen)| match seen {
            Some(seen) => format!("macro ..::{}: {} ({seen:?})", one.call, one.text),
            None => format!("macro ..::{}: {}", one.call, one.text),
        }));
        all.extend(
            types
                .iter()
                .map(|(ty, fact)| format!("type {ty}: {fact:?}")),
        );
        let insides = insides.iter();
        all.extend(insides.map(|(ty, way)| format!("type {ty}: opened_by({way})")));
        let packages = packages.iter();
        all.extend(packages.map(|(package, fact)| format!("package {package}: {fact:?}")));
        let aliases = aliases.iter();
        all.extend(aliases.map(|(name, text)| format!("alias {name}: {text}")));
        let preludes = preludes.iter();
        all.extend(preludes.map(|(name, usual)| format!("prelude {name}: {usual}")));
        all
    }
}

fn line(entry: &Entry) -> String {
    let Entry {
        owner,
        name,
        inputs,
        is_method,
        effect,
    } = entry;
    let what = match (owner, is_method) {
        (None, _) => "any",
        (_, true) => "method",
        (_, false) => "function",
    };
    let owner = owner.map_or_else(String::new, |owner| format!("{owner}::"));
    let inputs = inputs.map_or_else(String::new, |count| format!(" with {count}"));
    format!("{what} {owner}{name}{inputs}: {}", effect.text().join(" "))
}
