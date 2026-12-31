//! What the code in a `macro_rules` of the project is in each call of the macro.

use zeroday_ast::Type;

use crate::Code;

/// A type, field, case or function, as one call of a macro makes it. See [`Code::macro_versions`].
#[derive(Clone, Debug)]
pub struct MacroVersion<'a> {
    code: Code<'a>,
    /// `None` for code that no macro makes.
    version: Option<zeroday_ast::MacroVersion>,
}

impl<'a> Code<'a> {
    /// What a type, field, case or function of an own `macro_rules` is in each call of the macro.
    /// All other code has one version, which is the code itself, so a rule can ask this about
    /// everything.
    ///
    /// After `config!(Mail { host: String, password: Secret })`, the macro still has only one
    /// `$field: $ty`. Its [`Code::full_names`] are `crate::Mail::host` and `crate::Mail::password`,
    /// and [`Code::has_type_inside`] says yes to both types. Only the versions say which type
    /// belongs to which name.
    ///
    /// ```
    /// use zeroday_sdk::{Code, MacroVersion, ProjectCx};
    ///
    /// /// The fields with a password that anybody can read.
    /// fn readable<'a>(cx: &ProjectCx<'a>) -> Vec<MacroVersion<'a>> {
    ///     let fields = cx.types().into_iter().flat_map(Code::parts);
    ///     let mut all: Vec<MacroVersion> = fields.flat_map(Code::macro_versions).collect();
    ///     all.retain(|field| field.name() == "password" && field.has_type_inside("String"));
    ///     all
    /// }
    /// ```
    ///
    /// If nobody can tell what a call gives to the macro, the name is still one such as `$field`,
    /// and the problems of the scan name the macro.
    pub fn macro_versions(self) -> Vec<MacroVersion<'a>> {
        let versions = self.project().macro_versions(self.place).into_iter();
        let versions = versions.map(|version| MacroVersion {
            code: self,
            version: Some(version),
        });
        let mut found: Vec<MacroVersion> = versions.collect();
        if found.is_empty() {
            found.push(MacroVersion {
                code: self,
                version: None,
            });
        }
        found
    }
}

impl<'a> MacroVersion<'a> {
    /// The code itself. For all calls of a macro, that is the same code in the `macro_rules`.
    pub fn code(&self) -> Code<'a> {
        self.code
    }

    /// The call of the macro, such as `config!(..)`. That is where somebody can change it, so it is
    /// a good place for a finding. `None` for code that no macro makes.
    pub fn call(&self) -> Option<Code<'a>> {
        let place = self.version.as_ref()?.call();
        Some(Code { place, ..self.code })
    }

    /// Like [`Code::name`], but it is `password` for a `$field`.
    pub fn name(&self) -> &str {
        let own = self.code.name();
        let version = self.version.as_ref().filter(|_| own.starts_with('$'));
        let full = version.and_then(|version| version.names.first());
        full.map_or(own, |full| full.rsplit("::").next().unwrap_or(full))
    }

    /// Like [`Code::full_names`], only for this version.
    pub fn full_names(&self) -> Vec<String> {
        match &self.version {
            Some(version) => version.names.clone(),
            None => self.code.full_names(),
        }
    }

    /// Like [`Code::outer_type_of`], only for this version.
    pub fn outer_type_of(&self) -> Option<Type> {
        match &self.version {
            Some(version) => self
                .code
                .project()
                .type_in_version(self.code.place, version),
            None => self.code.outer_type_of(),
        }
    }

    /// Like [`Code::has_type_inside`], only for this version.
    pub fn has_type_inside(&self, wanted: &str) -> bool {
        let Some(version) = &self.version else {
            return self.code.has_type_inside(wanted);
        };
        self.code.run.check_own_name("has_type_inside", wanted);
        let project = self.code.project();
        let mut parts = self.code.parts_of_written_type();
        let is_written = parts.any(|part| {
            if !part.text().starts_with('$') {
                return part.is_named(wanted);
            }
            let given = project.given_in_version(part.place, version);
            let given = given.map(|place| Code { place, ..part });
            given.is_some_and(|given| given.inside().any(|part| part.is_named(wanted)))
        });
        is_written || self.code.is_type_inside(self.outer_type_of(), wanted)
    }
}
