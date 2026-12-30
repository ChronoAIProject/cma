//! Values for the durable audit-event envelope.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_policy_spec.rs");

/// The original deletion identity, 20 decimal digits, schema version, and supplied optional expiry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EventEnvelope<'a> {
    pub deletion_id: &'a str,
    pub separator: &'static str,
    pub sequence: Vec<u8>,
    pub schema_version: i64,
    pub expiry: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_envelope_rule(id, sequence, schema, expiry, result)))]
pub fn event_envelope<'a>(
    id: &'a str,
    sequence: u64,
    schema: i64,
    expiry: Option<&'a str>,
) -> EventEnvelope<'a> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(event_decimal_power, 22);
        assert(event_decimal_power(20) > u64::MAX as int);
    }
    EventEnvelope {
        deletion_id: id,
        separator: ":",
        sequence: event_sequence_decimal(sequence, 20),
        schema_version: schema,
        expiry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    result =>
    requires width <= 20, (sequence as int) < event_decimal_power(width as nat),
    ensures event_sequence_decimal_rule(sequence, width, result@),
    decreases width,
))]
pub fn event_sequence_decimal(sequence: u64, width: u8) -> Vec<u8> {
    if width == 0 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(event_decimal_power, 2); }
        return Vec::with_capacity(20);
    }
    let quotient = sequence / 10;
    let digit = (sequence % 10) as u8;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(event_decimal_power, 2);
        assert(event_decimal_power(width as nat) == 10 * event_decimal_power((width - 1) as nat));
        assert(sequence as int == quotient as int * 10 + digit as int);
        assert((quotient as int) < event_decimal_power((width - 1) as nat));
    }
    let mut digits = event_sequence_decimal(quotient, width - 1);
    let ascii_digit = b'0' + digit;
    append_event_digit(&mut digits, ascii_digit);
    digits
}

/// Append one ASCII decimal digit to the already encoded ordinal prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires 48 <= ascii_digit <= 57,
    ensures event_digit_append_rule(old(digits)@, ascii_digit, final(digits)@),
))]
pub fn append_event_digit(digits: &mut Vec<u8>, ascii_digit: u8) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost prefix = digits@; }
    digits.push(ascii_digit);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(event_decimal_value, 2);
        assert(digits@.drop_last() =~= prefix);
        assert(event_decimal_value(digits@) == 10 * event_decimal_value(prefix) + digits@.last() as int - 48);
    }
}
