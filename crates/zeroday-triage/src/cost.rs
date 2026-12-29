use std::ops::AddAssign;

use serde::{Serialize, Serializer};
use serde_json::Value;

/// What an answer took. `None` if the service does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Cost {
    /// How much text the model read and wrote. A token is about four letters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// What that cost.
    #[serde(serialize_with = "rounded", skip_serializing_if = "Option::is_none")]
    pub dollars: Option<f64>,
}

/// The sum can differ in the last digits, because answers come back in any order.
fn rounded<S: Serializer>(dollars: &Option<f64>, to: S) -> Result<S::Ok, S::Error> {
    dollars.map(|all| (all * 1e6).round() / 1e6).serialize(to)
}

impl Cost {
    /// Reads the `usage` of an answer. Numbers that make no sense are left out, because a
    /// wrong price is no reason to lose the answer.
    pub(crate) fn read(usage: &Value) -> Self {
        /// Nobody pays that much for one question.
        const MAX_DOLLARS: f64 = 1000.0;

        let tokens = |name: &str| usage[name].as_u64();
        let dollars = usage["cost"].as_f64();
        Cost {
            tokens: add(
                tokens("input_tokens"),
                tokens("output_tokens"),
                u64::saturating_add,
            ),
            dollars: dollars.filter(|cost| (0.0..=MAX_DOLLARS).contains(cost)),
        }
    }
}

impl AddAssign for Cost {
    fn add_assign(&mut self, other: Self) {
        self.tokens = add(self.tokens, other.tokens, u64::saturating_add);
        self.dollars = add(self.dollars, other.dollars, |a, b| a + b);
    }
}

/// The sum of what we know.
fn add<T>(one: Option<T>, two: Option<T>, sum: impl Fn(T, T) -> T) -> Option<T> {
    match (one, two) {
        (Some(one), Some(two)) => Some(sum(one, two)),
        (known, None) | (None, known) => known,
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
            tokens: Some(670),
            dollars: Some(1.0),
        };
        assert_eq!(cost, expected);
    }

    #[test]
    fn odd_numbers_are_left_out() {
        for usage in [
            Value::Null,
            json!({ "input_tokens": -1, "cost": -1 }),
            json!({ "input_tokens": "1", "cost": "1" }),
            json!({ "cost": 1e308 }),
        ] {
            assert_eq!(Cost::read(&usage), Cost::default(), "{usage}");
        }
    }

    #[test]
    fn large_numbers_do_not_crash() {
        let usage = json!({ "input_tokens": u64::MAX, "output_tokens": u64::MAX });
        let mut cost = Cost::read(&usage);
        cost += cost;
        assert_eq!((cost.tokens, cost.dollars), (Some(u64::MAX), None));
    }
}
