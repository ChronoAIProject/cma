use std::collections::BTreeMap;

use layer2_core::seconds_from_rfc3339;
use serde_json::Value;

pub(super) fn is_timestamp(value: &Value) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    if let Some((seconds, fraction)) = text.split_once('.') {
        return fraction.strip_suffix('Z').is_some_and(|digits| {
            !digits.is_empty()
                && digits.bytes().all(|digit| digit.is_ascii_digit())
                && seconds_from_rfc3339(&format!("{seconds}Z")).is_some()
        });
    }
    seconds_from_rfc3339(text).is_some()
}

pub(super) fn is_epoch_pointer(pointer: &str) -> bool {
    let field = pointer.rsplit('/').next().unwrap_or_default();
    field.ends_with("_at")
        || field.ends_with("_at_ms")
        || matches!(field, "timestamp" | "timestamp_ms" | "as_of" | "as_of_ms")
}

pub(super) fn uncaptured(
    actual: &Value,
    expected: &Value,
    captures: &BTreeMap<String, String>,
    pointer: &str,
) -> Option<String> {
    if actual == expected {
        return None;
    }
    match (actual, expected) {
        (Value::Object(fields), Value::Object(expected)) => {
            fields.iter().find_map(|(key, value)| {
                let previous = expected.get(key)?;
                let field = key.replace('~', "~0").replace('/', "~1");
                uncaptured(value, previous, captures, &format!("{pointer}/{field}"))
            })
        }
        (Value::Array(items), Value::Array(expected)) => items
            .iter()
            .zip(expected)
            .enumerate()
            .find_map(|(index, (value, previous))| {
                uncaptured(value, previous, captures, &format!("{pointer}/{index}"))
            }),
        _ => {
            let timestamp = (is_timestamp(actual) && is_timestamp(expected))
                || (is_epoch_pointer(pointer) && actual.is_number() && expected.is_number());
            (timestamp
                && !expected.as_str().is_some_and(|text| text.starts_with('$'))
                && !captures.values().any(|capture| capture == pointer))
            .then(|| pointer.to_owned())
        }
    }
}
