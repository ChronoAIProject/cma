use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::timestamps;

pub(super) struct Symbols {
    current: BTreeMap<String, Value>,
    captured_strings: Vec<(Value, Value)>,
    pending_seeds: BTreeSet<String>,
}

impl Default for Symbols {
    fn default() -> Self {
        Self {
            current: BTreeMap::from([
                (
                    "ephemeral_credential".into(),
                    Value::String(uuid::Uuid::new_v4().simple().to_string()),
                ),
                (
                    "recent_admission".into(),
                    Value::from(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs()
                            - 1,
                    ),
                ),
                (
                    "interaction_expiry".into(),
                    Value::from(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs()
                            + 3600,
                    ),
                ),
            ]),
            captured_strings: Vec::new(),
            pending_seeds: BTreeSet::new(),
        }
    }
}
impl Symbols {
    pub fn seed(&mut self, name: &str, actual: &Value, canonical: &Value) {
        self.capture(name, actual, canonical);
        self.pending_seeds.insert(name.to_owned());
    }

    pub fn assert_complete(&self) {
        assert!(
            self.pending_seeds.is_empty(),
            "unused seeded captures: {:?}",
            self.pending_seeds
        );
    }

    pub fn capture(&mut self, name: &str, actual: &Value, canonical: &Value) {
        self.pending_seeds.remove(name);
        assert!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
            "invalid capture symbol {name}"
        );
        assert!(
            actual.is_string() || actual.is_number(),
            "captures must identify scalar fields, never whole bodies"
        );
        assert_eq!(
            actual.is_string(),
            canonical.is_string(),
            "capture type differs for {name}"
        );
        assert_eq!(
            actual.is_number(),
            canonical.is_number(),
            "capture type differs for {name}"
        );
        if timestamps::is_timestamp(actual) {
            self.assert_timestamp(name, actual);
        } else if actual.is_string() {
            // IDs can recur elsewhere in the response.
            if let Some((_, previous)) = self
                .captured_strings
                .iter()
                .find(|(value, _)| value == actual)
            {
                assert_eq!(
                    previous, canonical,
                    "one actual value has conflicting canonical captures"
                );
            }
            self.captured_strings
                .push((actual.clone(), canonical.clone()));
        }
        self.current.insert(name.to_owned(), actual.clone());
    }

    fn assert_timestamp(&self, name: &str, actual: &Value) {
        if let Some(previous) = self.current.get(name) {
            assert_eq!(previous, actual, "timestamp capture {name} changed");
        }
    }

    pub fn capture_body(
        &mut self,
        case_id: &str,
        captures: &BTreeMap<String, String>,
        body: &mut Value,
        expected: &Value,
    ) {
        if let Some(pointer) = timestamps::uncaptured(body, expected, captures, "") {
            panic!(
                "{case_id}: uncaptured response timestamp at {pointer} (actual {}, expected {})",
                body.pointer(&pointer).expect("timestamp in actual body"),
                expected
                    .pointer(&pointer)
                    .expect("timestamp in expected body"),
            );
        }

        let mut by_pointer = Vec::new();
        for (symbol, pointer) in captures {
            assert!(
                pointer.starts_with('/'),
                "{case_id} invalid JSON capture pointer"
            );
            let actual = body
                .pointer(pointer)
                .unwrap_or_else(|| panic!("{case_id} missing actual capture {pointer}"));
            let canonical = expected
                .pointer(pointer)
                .unwrap_or_else(|| panic!("{case_id} missing canonical capture {pointer}"));
            let timestamp = timestamps::is_timestamp(actual);
            assert_eq!(
                timestamp,
                timestamps::is_timestamp(canonical),
                "{case_id} timestamp capture format differs at {pointer}"
            );
            if actual.is_number() && timestamps::is_epoch_pointer(pointer) {
                self.assert_timestamp(symbol, actual);
            }
            self.capture(symbol, actual, canonical);
            if actual.is_number() || timestamp {
                by_pointer.push((pointer, canonical));
            }
        }
        // Resolve every symbol from the original body, including captures that share a pointer.
        for (pointer, canonical) in by_pointer {
            body.pointer_mut(pointer)
                .expect("captured field is still present")
                .clone_from(canonical);
        }
    }

    pub fn resolve(&self, value: &Value) -> Value {
        match value {
            Value::String(text)
                if text.starts_with('$')
                    && text[1..]
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') =>
            {
                self.current
                    .get(&text[1..])
                    .unwrap_or_else(|| panic!("undefined capture token {text}"))
                    .clone()
            }
            Value::String(text) => Value::String(self.resolve_text(text)),
            Value::Array(values) => {
                Value::Array(values.iter().map(|value| self.resolve(value)).collect())
            }
            Value::Object(values) => Value::Object(
                values
                    .iter()
                    .map(|(key, value)| (key.clone(), self.resolve(value)))
                    .collect(),
            ),
            _ => value.clone(),
        }
    }

    pub fn resolve_text(&self, text: &str) -> String {
        let mut result = String::new();
        let mut remaining = text;
        while let Some(start) = remaining.find('$') {
            result.push_str(&remaining[..start]);
            remaining = &remaining[start + 1..];
            let length = remaining
                .bytes()
                .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                .count();
            assert!(length > 0, "empty capture token");
            let name = &remaining[..length];
            let value = self
                .current
                .get(name)
                .unwrap_or_else(|| panic!("undefined capture token ${name}"));
            result.push_str(
                value
                    .as_str()
                    .unwrap_or_else(|| panic!("non-string token ${name} embedded in text")),
            );
            remaining = &remaining[length..];
        }
        result.push_str(remaining);
        result
    }

    pub fn normalize(&self, value: Value) -> Value {
        if let Some((_, canonical)) = self
            .captured_strings
            .iter()
            .find(|(actual, _)| actual == &value)
        {
            return canonical.clone();
        }
        match value {
            Value::Array(values) => Value::Array(
                values
                    .into_iter()
                    .map(|value| self.normalize(value))
                    .collect(),
            ),
            Value::Object(values) => Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, self.normalize(value)))
                    .collect(),
            ),
            _ => value,
        }
    }

    pub fn response_tokens(&self, actual: Value, expected: &Value) -> Value {
        match (actual, expected) {
            (actual, Value::String(template)) if template.contains('$') => {
                assert_eq!(actual, self.resolve(expected), "response template mismatch");
                expected.clone()
            }
            (Value::Array(values), Value::Array(templates)) => Value::Array(
                values
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| {
                        templates.get(index).map_or_else(
                            || value.clone(),
                            |template| self.response_tokens(value.clone(), template),
                        )
                    })
                    .collect(),
            ),
            (Value::Object(values), Value::Object(templates)) => Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| {
                        let value = templates.get(&key).map_or_else(
                            || value.clone(),
                            |template| self.response_tokens(value.clone(), template),
                        );
                        (key, value)
                    })
                    .collect(),
            ),
            (actual, _) => actual,
        }
    }
}

#[test]
fn named_captures_resolve_recursively_and_normalize_only_exact_scalars() {
    let mut symbols = Symbols::default();
    symbols.capture(
        "agent_id",
        &Value::String("agt_real".into()),
        &Value::String("agt_contract".into()),
    );
    assert_eq!(
        symbols.resolve(&serde_json::json!({"path":"/agents/$agent_id", "ids":["$agent_id"]})),
        serde_json::json!({"path":"/agents/agt_real", "ids":["agt_real"]})
    );
    assert_eq!(
        symbols.normalize(serde_json::json!({"id":"agt_real", "text":"prefix agt_real"})),
        serde_json::json!({"id":"agt_contract", "text":"prefix agt_real"})
    );
}

#[test]
fn timestamps_with_the_same_actual_value_keep_their_own_expected_values() {
    let mut symbols = Symbols::default();
    let tick = "2027-01-02T00:00:00Z";
    let mut body = serde_json::json!({"created_at": tick, "updated_at": tick, "fixed_at": tick});
    let expected = serde_json::json!({
        "created_at": "2026-09-05T00:00:00Z",
        "updated_at": "2026-09-06T00:00:00Z",
        "fixed_at": tick
    });
    let captures = BTreeMap::from([
        ("created".into(), "/created_at".into()),
        ("updated".into(), "/updated_at".into()),
    ]);
    symbols.capture_body("timestamps", &captures, &mut body, &expected);
    assert_eq!(symbols.normalize(body), expected);
    assert_eq!(symbols.resolve(&serde_json::json!("$created")), tick);
}

#[test]
fn always_on_writes_capture_their_own_timestamps() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../layer1-public/tests/fixtures/public-contract/auto-pause.json"
    ))
    .unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    // These are two writes. They may complete within one second or on different ticks.
    for revoked_at in ["2027-01-02T00:00:00Z", "2027-01-02T00:00:01Z"] {
        let mut symbols = Symbols::default();
        for (id, updated_at) in [
            ("auto-pause-admin-always-on", "2027-01-02T00:00:00Z"),
            ("auto-pause-admin-revoke", revoked_at),
        ] {
            let case = cases.iter().find(|case| case["id"] == id).unwrap();
            let expected = &case["response"]["body"];
            let mut actual = expected.clone();
            actual["updated_at"] = Value::String(updated_at.into());
            let captures = serde_json::from_value(case["captures"].clone()).unwrap();
            symbols.capture_body(id, &captures, &mut actual, expected);
            assert_eq!(&actual, expected);
        }
    }
}

#[test]
#[should_panic(expected = "clock: uncaptured response timestamp at /events/0/last~1activity~0")]
fn one_capture_cannot_normalize_another_field_with_the_same_clock_value() {
    let mut body = serde_json::json!({
        "updated_at": "2027-01-02T00:00:00Z",
        "events": [{"last/activity~": "2027-01-02T00:00:00Z"}]
    });
    let expected = serde_json::json!({
        "updated_at": "2026-09-05T00:00:00Z",
        "events": [{"last/activity~": "2026-09-05T00:00:00Z"}]
    });
    let captures = BTreeMap::from([("updated".into(), "/updated_at".into())]);
    Symbols::default().capture_body("clock", &captures, &mut body, &expected);
}

#[test]
#[should_panic(expected = "clock: uncaptured response timestamp at /data/0/created_at")]
fn numeric_timestamps_require_their_own_capture() {
    let mut body = serde_json::json!({"data": [{"created_at": 1_798_848_001}]});
    let expected = serde_json::json!({"data": [{"created_at": 1_788_566_400}]});
    Symbols::default().capture_body("clock", &BTreeMap::new(), &mut body, &expected);
}

#[test]
#[should_panic(expected = "timestamp capture queued_edit_at changed")]
fn a_replay_cannot_change_the_stored_admitted_at() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../layer1-public/tests/fixtures/public-contract/queued-input-v2.json"
    ))
    .unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    let mut symbols = Symbols::default();
    for (id, admitted_at) in [
        ("queued-input-v2-owner-edit", "2027-01-02T00:00:00Z"),
        ("queued-input-v2-owner-replay", "2027-01-02T00:00:00Z"),
        ("queued-input-v2-owner-replay", "2027-01-02T00:00:01Z"),
    ] {
        let case = cases.iter().find(|case| case["id"] == id).unwrap();
        let expected = &case["response"]["body"];
        let mut actual = expected.clone();
        actual["edit"]["receipt"]["admitted_at"] = Value::String(admitted_at.into());
        let captures = serde_json::from_value(case["captures"].clone()).unwrap();
        symbols.capture_body(id, &captures, &mut actual, expected);
        assert_eq!(
            &symbols.normalize(symbols.response_tokens(actual, expected)),
            expected
        );
    }
}

#[test]
#[should_panic(expected = "undefined capture token")]
fn undefined_capture_tokens_are_refused() {
    Symbols::default().resolve_text("/$missing");
}

#[test]
#[should_panic(expected = "captures must identify scalar fields")]
fn captures_cannot_hide_an_entire_response_body() {
    Symbols::default().capture(
        "all",
        &serde_json::json!({"field":1}),
        &serde_json::json!({"field":2}),
    );
}

#[test]
fn response_tokens_preserve_exact_surrounding_snippet_text() {
    let mut symbols = Symbols::default();
    symbols.capture(
        "id",
        &Value::String("public_real".into()),
        &Value::String("public_contract".into()),
    );
    let expected = serde_json::json!({"html":"<a href=\"/t/$id\">Launch</a>"});
    let actual = serde_json::json!({"html":"<a href=\"/t/public_real\">Launch</a>"});
    assert_eq!(symbols.response_tokens(actual, &expected), expected);
}

#[test]
#[should_panic(expected = "response template mismatch")]
fn response_tokens_do_not_mask_snippet_regressions() {
    let mut symbols = Symbols::default();
    symbols.capture(
        "id",
        &Value::String("public_real".into()),
        &Value::String("public_contract".into()),
    );
    symbols.response_tokens(
        serde_json::json!("/wrong/public_real"),
        &serde_json::json!("/t/$id"),
    );
}

#[test]
#[should_panic(expected = "undefined capture token")]
fn response_tokens_refuse_unbound_symbols() {
    Symbols::default().response_tokens(
        serde_json::json!("/t/unknown"),
        &serde_json::json!("/t/$unknown"),
    );
}
