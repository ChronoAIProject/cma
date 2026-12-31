//! Check the managed gateway's decoded credit refusal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_credit_evidence_spec.rs");

// NyxID Usage Billing Lago specification §8 defines this code for InsufficientCredits.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const INSUFFICIENT_CREDITS_CODE: u64 = 11_300;

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures gateway_credit_symbol_rule(error, matches),
))]
pub fn gateway_credit_symbol(error: &str) -> bool {
    error == "insufficient_credits"
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures gateway_credit_unsigned_code_rule(code, matches),
))]
pub fn gateway_credit_unsigned_code(code: u64) -> bool {
    code == INSUFFICIENT_CREDITS_CODE
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures gateway_credit_signed_code_rule(code, matches),
))]
pub fn gateway_credit_signed_code(code: i64) -> bool {
    code == INSUFFICIENT_CREDITS_CODE as i64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum GatewayCreditField {
    Error,
    Code,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GatewayCreditValue<'a> {
    Text(&'a str),
    Unsigned(u64),
    Signed(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures gateway_credit_field_rule(key, field)))]
pub fn gateway_credit_field(key: &str) -> GatewayCreditField {
    if key == "error" {
        GatewayCreditField::Error
    } else if key == "error_code" {
        GatewayCreditField::Code
    } else {
        GatewayCreditField::Other
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures gateway_credit_field_value_rule(field, value, matches)))]
pub fn gateway_credit_field_matches(field: GatewayCreditField, value: GatewayCreditValue<'_>) -> bool {
    match (field, value) {
        (GatewayCreditField::Error, GatewayCreditValue::Text(text)) => gateway_credit_symbol(text),
        (GatewayCreditField::Code, GatewayCreditValue::Unsigned(code)) => gateway_credit_unsigned_code(code),
        (GatewayCreditField::Code, GatewayCreditValue::Signed(code)) => gateway_credit_signed_code(code),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures gateway_credit_record_field_rule(fields, field, matched, result)))]
pub fn gateway_credit_record_field(fields: (bool, bool), field: GatewayCreditField, matched: bool) -> (bool, bool) {
    match field {
        GatewayCreditField::Error => (matched, fields.1),
        GatewayCreditField::Code => (fields.0, matched),
        GatewayCreditField::Other => fields,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures gateway_credit_fields_result_rule(fields, confirmed)))]
pub fn gateway_credit_fields_match(fields: (bool, bool)) -> bool {
    fields.0 && fields.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures gateway_credit_body_bound_rule(bytes, admitted)))]
pub fn gateway_credit_body_within_bound(bytes: usize) -> bool {
    bytes <= 4 * 1024 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures gateway_credit_parsed_rule(parsed, confirmed)))]
pub fn gateway_credit_parsed(parsed: Option<bool>) -> bool {
    matches!(parsed, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures gateway_credit_observed_field_rule(fields, field, value, next)))]
pub fn gateway_credit_record_observed(
    fields: (bool, bool),
    field: GatewayCreditField,
    value: GatewayCreditValue<'_>,
) -> (bool, bool) {
    let matched = gateway_credit_field_matches(field, value);
    gateway_credit_record_field(fields, field, matched)
}
