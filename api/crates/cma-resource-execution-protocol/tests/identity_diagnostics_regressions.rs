use cma_resource_execution_protocol::{Digest, OpaqueId};
use serde::de::value::{BoolDeserializer, Error as ValueError, U64Deserializer, UnitDeserializer};
use serde::Deserialize;
use std::fmt;

const DIGEST_ONE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const DIGEST_TWO: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

#[derive(Default)]
struct RejectWrite {
    text: String,
    calls: usize,
}

impl fmt::Write for RejectWrite {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.text.push_str(text);
        self.calls += 1;
        Err(fmt::Error)
    }
}

fn assert_write_error(args: fmt::Arguments<'_>, expected: &str) {
    let mut writer = RejectWrite::default();
    assert_eq!(fmt::write(&mut writer, args), Err(fmt::Error));
    assert_eq!(writer.text, expected);
    assert_eq!(writer.calls, 1);
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct PlainExpected(String);

impl serde::de::Error for PlainExpected {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self(message.to_string())
    }

    fn invalid_type(_: serde::de::Unexpected<'_>, expected: &dyn serde::de::Expected) -> Self {
        let plain = expected.to_string();
        let alternate = format!("{expected:#}");
        assert_eq!(alternate, plain);
        assert_eq!(format!("{expected:*>40.2}"), plain);
        assert_write_error(format_args!("{expected}"), &plain);
        assert_write_error(format_args!("{expected:#}"), &plain);
        assert_write_error(format_args!("{expected:*>40.2}"), &plain);
        Self(plain)
    }
}

#[test]
fn debug_redaction_ignores_payload_and_propagates_plain_write_errors() {
    let max_utf8 = format!("A{}Z", "甲".repeat(42));
    assert_eq!(max_utf8.len(), 128);
    for raw in ["id-1", " Id:甲 ", max_utf8.as_str()] {
        let opaque = OpaqueId::new(raw).unwrap();
        assert_eq!(opaque.as_str(), raw);
        assert_eq!(format!("{opaque:?}"), "OpaqueId([redacted])");
        assert_eq!(format!("{opaque:#?}"), "OpaqueId([redacted])");
        assert_eq!(format!("{opaque:*>40.2?}"), "OpaqueId([redacted])");
        assert_write_error(format_args!("{opaque:?}"), "OpaqueId([redacted])");
        assert_write_error(format_args!("{opaque:#?}"), "OpaqueId([redacted])");
        assert_write_error(format_args!("{opaque:*>40.2?}"), "OpaqueId([redacted])");
    }

    for raw in [DIGEST_ONE, DIGEST_TWO] {
        let digest = Digest::new(raw).unwrap();
        assert_eq!(digest.as_str(), raw);
        assert_eq!(format!("{digest:?}"), "Digest([redacted])");
        assert_eq!(format!("{digest:#?}"), "Digest([redacted])");
        assert_eq!(format!("{digest:*>40.2?}"), "Digest([redacted])");
        assert_write_error(format_args!("{digest:?}"), "Digest([redacted])");
        assert_write_error(format_args!("{digest:#?}"), "Digest([redacted])");
        assert_write_error(format_args!("{digest:*>40.2?}"), "Digest([redacted])");
    }
}

#[test]
fn identity_visitors_preserve_exact_expectations_across_wire_types() {
    let input = BoolDeserializer::<ValueError>::new(true);
    let err = OpaqueId::deserialize(input).unwrap_err();
    assert_eq!(
        err.to_string(),
        "invalid type: boolean `true`, expected a bounded opaque identifier"
    );

    let input = BoolDeserializer::<ValueError>::new(false);
    let err = Digest::deserialize(input).unwrap_err();
    assert_eq!(
        err.to_string(),
        "invalid type: boolean `false`, expected a lowercase SHA-256 digest"
    );

    let input = U64Deserializer::<PlainExpected>::new(5);
    let err = OpaqueId::deserialize(input).unwrap_err();
    assert_eq!(err.0, "a bounded opaque identifier");

    let input = U64Deserializer::<PlainExpected>::new(5);
    let err = Digest::deserialize(input).unwrap_err();
    assert_eq!(err.0, "a lowercase SHA-256 digest");

    let input = UnitDeserializer::<PlainExpected>::new();
    let err = OpaqueId::deserialize(input).unwrap_err();
    assert_eq!(err.0, "a bounded opaque identifier");

    let input = UnitDeserializer::<PlainExpected>::new();
    let err = Digest::deserialize(input).unwrap_err();
    assert_eq!(err.0, "a lowercase SHA-256 digest");

    let input = BoolDeserializer::<PlainExpected>::new(true);
    let err = OpaqueId::deserialize(input).unwrap_err();
    assert_eq!(err.0, "a bounded opaque identifier");

    let input = BoolDeserializer::<PlainExpected>::new(false);
    let err = Digest::deserialize(input).unwrap_err();
    assert_eq!(err.0, "a lowercase SHA-256 digest");
}
