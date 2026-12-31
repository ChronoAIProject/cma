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

/// Require both credit discriminators from the decoded gateway response.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures gateway_credit_refusal_rule(error, code, confirmed),
))]
pub fn gateway_credit_refused(error: Option<&str>, code: Option<u64>) -> bool {
    match (error, code) {
        (Some(error), Some(code)) => {
            gateway_credit_symbol(error) && gateway_credit_unsigned_code(code)
        }
        _ => false,
    }
}

/// Find the unchanged JSON suffix after the gateway's exact credit envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(offset =>
    ensures gateway_credit_envelope_rule(message@, offset),
))]
pub fn gateway_credit_body_start(message: &[u8]) -> Option<usize> {
    // The gateway renders "unexpected status 402 Payment Required:".
    let prefix: &[u8] = &[
        b'u', b'n', b'e', b'x', b'p', b'e', b'c', b't', b'e', b'd', b' ',
        b's', b't', b'a', b't', b'u', b's', b' ', b'4', b'0', b'2', b' ',
        b'P', b'a', b'y', b'm', b'e', b'n', b't', b' ',
        b'R', b'e', b'q', b'u', b'i', b'r', b'e', b'd', b':',
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= gateway_credit_prefix());
    }
    let length = prefix.len();
    if message.len() < length {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            prefix@ =~= gateway_credit_prefix(),
            length == prefix.len(),
            index <= length <= message.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] message@[i] == prefix@[i],
        decreases length - index,
    ))]
    while index < length {
        if message[index] != prefix[index] {
            return None;
        }
        index += 1;
    }
    Some(length)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayCreditDecoder {
    Legacy,
    Bounded,
}

// Rule — Only the bounded mode uses the streaming decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(decoder => ensures gateway_credit_decoder_rule(bounded_json, decoder)))]
pub fn gateway_credit_decoder(bounded_json: bool) -> GatewayCreditDecoder {
    if bounded_json {
        GatewayCreditDecoder::Bounded
    } else {
        GatewayCreditDecoder::Legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECOVERY: &str = "The Agent turn ended because the model billing account has insufficient credits (HTTP 402). Earlier work may have produced results. Review the conversation and ask the Sandbox owner to confirm and top up the account used for model requests. Then send a new message to continue. This failed turn will not be replayed automatically. Repeating a task may repeat effects that already occurred.";

#[cfg_attr(verus_keep_ghost, verus_spec(output => ensures gateway_credit_output_rule(decision, output)))]
pub fn gateway_credit_output(decision: Option<bool>) -> Option<(&'static str, &'static str)> {
    if gateway_credit_parsed(decision) {
        Some(("insufficient_credits", RECOVERY))
    } else {
        None
    }
}
