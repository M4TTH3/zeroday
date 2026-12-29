/// When the AI model decides something, and how much it gets to see.
///
/// ```
/// use zeroday_sdk::Limits;
///
/// let limits = Limits::new().dismiss_at(0.9).max_steps(80);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Limits {
    /// A finding is dismissed if the model is at least this sure that it is a
    /// false alarm, from 0 to 1.
    pub dismiss_at: f64,
    /// A finding is `open` if the model is at most this sure. Anything between
    /// the two is `needs_review`.
    pub report_at: f64,
    /// A finding is `unlikely` if the model is at least this sure that the data on
    /// its route never gets to the reported code.
    pub unlikely_at: f64,
    /// A finding is `unlikely` if its route has more steps.
    pub max_steps: usize,
    /// How many functions of a route the model sees. If there are more, it sees the
    /// last ones. It sees all functions of a route of calls.
    pub max_functions: usize,
    /// How long the reported code, the steps and the functions can be together, in
    /// characters. Up to 12,000 for helpers come on top. If not all functions fit, the
    /// model sees fewer. If even the last one does not fit, the finding is `untriaged`.
    pub max_characters: usize,
}

/// Below this, real bugs would be dismissed too, or be `unlikely`.
const LOWEST_SURE: f64 = 0.7;

impl Limits {
    /// Dismissed at 0.8, open at 0.3, and unlikely at 0.7 or with more than 50 steps.
    /// The model sees 3 functions and 48,000 characters.
    pub fn new() -> Self {
        Limits {
            dismiss_at: 0.8,
            report_at: 0.3,
            unlikely_at: 0.7,
            max_steps: 50,
            max_functions: 3,
            max_characters: 48_000,
        }
    }

    /// Changes when a finding is dismissed. The scan refuses to start with less
    /// than 0.7.
    pub fn dismiss_at(self, dismiss_at: f64) -> Self {
        Limits { dismiss_at, ..self }
    }

    /// Changes when a finding is `open`.
    pub fn report_at(self, report_at: f64) -> Self {
        Limits { report_at, ..self }
    }

    /// Changes when a finding is `unlikely` because the model says that its route is
    /// wrong. The scan refuses to start with less than 0.7.
    pub fn unlikely_at(self, unlikely_at: f64) -> Self {
        Limits {
            unlikely_at,
            ..self
        }
    }

    /// Changes how many steps a route can have, from 2 to 200. With more, the finding is
    /// `unlikely`, and nobody asks the model about it.
    pub fn max_steps(self, max_steps: usize) -> Self {
        Limits { max_steps, ..self }
    }

    /// Changes how many functions of a route the model sees. At least 1.
    pub fn max_functions(self, max_functions: usize) -> Self {
        Limits {
            max_functions,
            ..self
        }
    }

    /// Changes how much code the model sees, from 10,000 to 100,000 characters. More code
    /// costs more, and the answers get worse if most of it has nothing to do with the
    /// question.
    pub fn max_characters(self, max_characters: usize) -> Self {
        Limits {
            max_characters,
            ..self
        }
    }

    /// What is wrong with the numbers, if anything is.
    #[doc(hidden)]
    pub fn problem(self) -> Option<String> {
        let sure = LOWEST_SURE..=1.0;
        // The model cannot read much more at once.
        let characters = 10_000..=100_000;
        let what = if !sure.contains(&self.dismiss_at) {
            format!("dismiss_at has to be {LOWEST_SURE} to 1")
        } else if !(0.0..self.dismiss_at).contains(&self.report_at) {
            "report_at has to be 0 or more, and less than dismiss_at".to_owned()
        } else if !sure.contains(&self.unlikely_at) {
            format!("unlikely_at has to be {LOWEST_SURE} to 1")
        } else if !(2..=200).contains(&self.max_steps) {
            "max_steps has to be 2 to 200".to_owned()
        } else if self.max_functions == 0 {
            "max_functions has to be 1 or more".to_owned()
        } else if !characters.contains(&self.max_characters) {
            "max_characters has to be 10000 to 100000".to_owned()
        } else {
            return None;
        };
        Some(what)
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_limits_are_refused() {
        let new = Limits::new;
        for limits in [
            new(),
            new().dismiss_at(0.7),
            new().dismiss_at(1.0),
            new().report_at(0.0),
            new().unlikely_at(1.0),
            new().max_steps(2),
            new().max_steps(200),
            new().max_functions(usize::MAX),
            new().max_characters(100_000),
        ] {
            assert_eq!(limits.problem(), None, "{limits:?}");
        }
        for (limits, name) in [
            (new().dismiss_at(0.69), "dismiss_at"),
            (new().dismiss_at(1.1), "dismiss_at"),
            (new().dismiss_at(f64::NAN), "dismiss_at"),
            (new().report_at(0.8), "report_at"),
            (new().report_at(-0.1), "report_at"),
            (new().unlikely_at(0.69), "unlikely_at"),
            (new().unlikely_at(f64::NAN), "unlikely_at"),
            (new().max_steps(1), "max_steps"),
            (new().max_steps(201), "max_steps"),
            (new().max_functions(0), "max_functions"),
            (new().max_characters(9_999), "max_characters"),
            (new().max_characters(100_001), "max_characters"),
        ] {
            let problem = limits.problem().unwrap_or_default();
            assert!(problem.starts_with(name), "{limits:?} {problem}");
        }
    }
}
