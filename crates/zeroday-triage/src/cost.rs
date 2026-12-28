use std::ops::AddAssign;

use serde_json::Value;

/// What the model used to answer. Zero if the service does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    /// How much text it read and wrote. A token is about four letters.
    pub tokens: u64,
    /// What that cost.
    pub dollars: f64,
}

impl Cost {
    /// Reads the `usage` of an answer. Odd numbers count as zero, because a wrong price
    /// is no reason to lose the answer.
    pub(crate) fn read(usage: &Value) -> Self {
        let tokens = |name: &str| usage[name].as_u64().unwrap_or_default();
        let dollars = usage["cost"].as_f64().filter(|cost| *cost >= 0.0);
        Cost {
            tokens: tokens("input_tokens").saturating_add(tokens("output_tokens")),
            dollars: dollars.unwrap_or_default(),
        }
    }
}

impl AddAssign for Cost {
    fn add_assign(&mut self, other: Self) {
        self.tokens = self.tokens.saturating_add(other.tokens);
        self.dollars += other.dollars;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_what_the_service_says() {
        let usage = json!({ "input_tokens": 315, "output_tokens": 20, "cost": 0.5 });
        let mut cost = Cost::read(&usage);
        cost += cost;
        let expected = Cost {
            tokens: 670,
            dollars: 1.0,
        };
        assert_eq!(cost, expected);
    }

    #[test]
    fn odd_numbers_are_zero() {
        for usage in [
            Value::Null,
            json!({ "input_tokens": -1, "cost": -1 }),
            json!({ "input_tokens": "1", "cost": "1" }),
        ] {
            assert_eq!(Cost::read(&usage), Cost::default(), "{usage}");
        }
    }

    #[test]
    fn large_numbers_do_not_crash() {
        let usage = json!({ "input_tokens": u64::MAX, "output_tokens": u64::MAX });
        let mut cost = Cost::read(&usage);
        cost += cost;
        assert_eq!(cost.tokens, u64::MAX);
    }
}
