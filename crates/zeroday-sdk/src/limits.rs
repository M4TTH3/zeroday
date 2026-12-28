/// How sure the AI model has to be, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// A finding is dismissed if the model is at least this sure that it is a
    /// false alarm.
    pub dismiss: f64,
    /// A finding is reported if the model is at most this sure. Anything
    /// between the two needs a review.
    pub report: f64,
}

impl Limits {
    /// Below this, real bugs would be dismissed too.
    pub const LOWEST_DISMISS: f64 = 0.7;

    /// Dismiss at 0.8, report at 0.3.
    pub fn new() -> Self {
        Limits {
            dismiss: 0.8,
            report: 0.3,
        }
    }

    /// Changes when a finding is dismissed. The scan refuses to start with less
    /// than 0.7.
    pub fn dismiss_at(self, dismiss: f64) -> Self {
        Limits { dismiss, ..self }
    }

    /// Changes when a finding is reported.
    pub fn report_at(self, report: f64) -> Self {
        Limits { report, ..self }
    }

    /// Whether the numbers make sense.
    pub fn are_valid(self) -> bool {
        (Self::LOWEST_DISMISS..=1.0).contains(&self.dismiss)
            && (0.0..self.dismiss).contains(&self.report)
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
        ] {
            assert!(limits.are_valid(), "{limits:?}");
        }
        for limits in [
            new().dismiss_at(0.69),
            new().dismiss_at(1.1),
            new().dismiss_at(f64::NAN),
            new().report_at(0.8),
            new().report_at(-0.1),
        ] {
            assert!(!limits.are_valid(), "{limits:?}");
        }
    }
}
