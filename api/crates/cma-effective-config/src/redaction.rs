use crate::descriptor::Descriptor;
use crate::descriptor_validity::checked_label;
use crate::projection_rules::{
    accepted_number, project_optional, project_origin_list, retain_origin, valid_origin_authority,
    valid_origin_bytes, Number, ParsedOrigin,
};
use serde::Serialize;
use std::time::Duration;
use url::Url;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod sealed {
    pub trait Sealed {}
}

/// The shared registry admits only the reviewed primitive projections.
///
/// ```compile_fail
/// use cma_effective_config::{ReadPhase, Scope, Setting};
/// static LOOSE: Setting<String> = Setting::public_string("LOOSE", Scope::Serve, ReadPhase::Startup);
/// ```
pub trait PublicProjection: sealed::Sealed {
    #[doc(hidden)]
    fn project(self) -> Option<PublicValue>;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq)]
pub enum PublicValue {
    Null,
    Boolean(bool),
    Text(String),
    List(Vec<String>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicValueWire<'a> {
    Unit,
    Boolean(bool),
    Text(&'a str),
    List(&'a [String]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(wire => ensures crate::checked_projection::public_value_wire_rule(value, wire)))]
pub fn public_value_wire(value: &PublicValue) -> PublicValueWire<'_> {
    match value {
        PublicValue::Null => PublicValueWire::Unit,
        PublicValue::Boolean(value) => PublicValueWire::Boolean(*value),
        PublicValue::Text(value) => PublicValueWire::Text(value.as_str()),
        PublicValue::List(values) => PublicValueWire::List(values.as_slice()),
    }
}

impl Serialize for PublicValue {
    // formal: core — Serialize the checked wire representation of the sanitized value. | redaction::public_value_wire
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match public_value_wire(self) {
            PublicValueWire::Unit => serializer.serialize_unit(),
            PublicValueWire::Boolean(value) => serializer.serialize_bool(value),
            PublicValueWire::Text(value) => serializer.serialize_str(value),
            PublicValueWire::List(values) => values.serialize(serializer),
        }
    }
}

impl sealed::Sealed for bool {}
impl PublicProjection for bool {
    // formal: no decision — Carry the original Boolean in its public value variant.
    fn project(self) -> Option<PublicValue> {
        Some(PublicValue::Boolean(self))
    }
}

impl sealed::Sealed for i64 {}
impl PublicProjection for i64 {
    // formal: core — Carry the full signed integer to the decimal formatter. | projection_rules::accepted_number
    fn project(self) -> Option<PublicValue> {
        render_number(Number::Signed(self))
    }
}

impl sealed::Sealed for u64 {}
impl PublicProjection for u64 {
    // formal: core — Carry the full unsigned integer to the decimal formatter. | projection_rules::accepted_number
    fn project(self) -> Option<PublicValue> {
        render_number(Number::Unsigned(self))
    }
}

impl sealed::Sealed for Duration {}
impl PublicProjection for Duration {
    // formal: core — Carry the exact whole nanosecond count to the decimal formatter. | projection_rules::accepted_number
    fn project(self) -> Option<PublicValue> {
        render_number(Number::Nanoseconds(self.as_nanos()))
    }
}

impl sealed::Sealed for f32 {}
impl PublicProjection for f32 {
    // formal: core — Publish the exact lowercase hexadecimal bits of finite f32 values. | projection_rules::accepted_number
    fn project(self) -> Option<PublicValue> {
        render_number(Number::Float32(self.to_bits()))
    }
}

impl sealed::Sealed for f64 {}
impl PublicProjection for f64 {
    // formal: core — Publish the exact lowercase hexadecimal bits of finite f64 values. | projection_rules::accepted_number
    fn project(self) -> Option<PublicValue> {
        render_number(Number::Float64(self.to_bits()))
    }
}

// formal: core — Render the admitted numeric payload in its original format and propagate refusal. | projection_rules::accepted_number
fn render_number(number: Number) -> Option<PublicValue> {
    let text = match accepted_number(number)? {
        Number::Signed(value) => value.to_string(),
        Number::Unsigned(value) => value.to_string(),
        Number::Nanoseconds(value) => value.to_string(),
        Number::Float32(bits) => format!("{bits:08x}"),
        Number::Float64(bits) => format!("{bits:016x}"),
    };
    Some(PublicValue::Text(text))
}

impl<T: PublicProjection> sealed::Sealed for Option<T> {}
impl<T: PublicProjection> PublicProjection for Option<T> {
    // formal: core — Project the original present value or emit a null for absence. | projection_rules::project_optional
    fn project(self) -> Option<PublicValue> {
        project_optional(self, PublicValue::Null, T::project)
    }
}

// formal: core — Project the exact valid label at the requested index as text. | descriptor_validity::checked_label
pub(crate) fn label(descriptor: &Descriptor, index: usize) -> Option<PublicValue> {
    checked_label(descriptor.labels, index).map(|label| PublicValue::Text(label.into()))
}

// formal: core — Screen the original bytes and parsed components and keep the original origin text when both checks pass. | projection_rules::retain_origin
fn checked_origin(text: &str) -> Option<String> {
    if !valid_origin_bytes(text.as_bytes()) {
        return None;
    }
    let (_, input_authority) = text.split_once("://")?;
    if !valid_origin_authority(input_authority.as_bytes()) {
        return None;
    }
    let parsed = Url::parse(text).ok()?;
    let observed = ParsedOrigin {
        scheme: parsed.scheme(),
        host_present: parsed.has_host(),
        username: parsed.username(),
        password_present: parsed.password().is_some(),
        query_present: parsed.query().is_some(),
        fragment_present: parsed.fragment().is_some(),
        path: parsed.path(),
        normalized_len: parsed.as_str().len(),
    };
    retain_origin(text, observed).map(str::to_owned)
}

// formal: core — Render the original accepted origin as text and preserve any refusal. | projection_rules::retain_origin
pub(crate) fn origin(text: &str) -> Option<PublicValue> {
    checked_origin(text).map(PublicValue::Text)
}

// formal: core — Enforce the list bound before reading elements and keep the ordered originals only if every origin is accepted. | projection_rules::project_origin_list
pub(crate) fn origins(values: &[impl AsRef<str>]) -> Option<PublicValue> {
    project_origin_list(values, |value| checked_origin(value.as_ref())).map(PublicValue::List)
}
