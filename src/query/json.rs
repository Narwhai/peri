//! Between serde's JSON and Rune's: `rune::prefs` stores `rune_json` values and knows nothing of
//! serde, which Peri's saved types derive.

use rune::rune_json::Value as Rune;
use serde_json::{Number, Value};

pub fn to_rune(value: Value) -> Rune {
    match value {
        Value::Null => Rune::Null,
        Value::Bool(b) => Rune::Bool(b),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Rune::Int(i),
            (None, Some(u)) => Rune::Uint(u),
            (None, None) => n.as_f64().map_or(Rune::Null, Rune::Float),
        },
        Value::String(s) => Rune::String(s),
        Value::Array(items) => Rune::Array(items.into_iter().map(to_rune).collect()),
        Value::Object(entries) => Rune::Object(entries.into_iter().map(|(k, v)| (k, to_rune(v))).collect()),
    }
}

pub fn from_rune(value: &Rune) -> Value {
    match value {
        Rune::Null => Value::Null,
        Rune::Bool(b) => Value::Bool(*b),
        Rune::Int(i) => Value::from(*i),
        Rune::Uint(u) => Value::from(*u),
        // JSON has no NaN or infinity, so a parsed number is always finite.
        Rune::Float(f) => Number::from_f64(*f).map_or(Value::Null, Value::Number),
        Rune::String(s) => Value::String(s.clone()),
        Rune::Array(items) => Value::Array(items.iter().map(from_rune).collect()),
        Rune::Object(entries) => Value::Object(entries.iter().map(|(k, v)| (k.clone(), from_rune(v))).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_the_trip_through_rune() {
        let value = serde_json::json!({
            "null": null, "bool": true, "int": -3, "max": u64::MAX, "min": i64::MIN,
            "whole": 1.0, "fraction": 0.1, "f32": 1.1f32, "text": "Beyoncé \"é\"\n", "list": [1, [], {}], "nested": { "a": { "b": [null] } },
        });
        assert_eq!(from_rune(&to_rune(value.clone())), value);
    }
}
