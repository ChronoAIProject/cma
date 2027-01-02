//! Allocated producer receipt and cursor rules.

use crate::{
    completeness_contract::digest,
    usage_outbox_rules::{outbox_decimal, same_outbox_text},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_transport_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    Unavailable,
    RateLimited(u64),
    Unauthorized,
    Forbidden,
    CursorChanged,
    Prerequisite,
    Conflict,
    Invalid,
}

/// The allocated transport checks the version nibble and canonical spelling.
/// Its retained identifiers allow all hexadecimal variant nibbles.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_wire_id_rule(value.spec_bytes(), result)))]
pub fn allocated_wire_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), bytes.len() == 36, index <= 36,
            forall |i: int| 0 <= i < index ==> allocated_wire_uuid_byte(i, #[trigger] bytes@[i]),
        decreases 36 - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        let valid = match index {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'4',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        };
        if !valid {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptFields<'a> {
    pub receipt_id: &'a str,
    pub event_id: &'a str,
    pub stream_id: &'a str,
    pub sequence: &'a str,
    pub digest: &'a str,
    pub accepted_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptEvent<'a> {
    pub event_id: &'a str,
    pub stream_id: &'a str,
    pub sequence: u64,
    pub digest: &'a str,
    pub produced_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_latest_rule(now, result)))]
pub fn receipt_latest(now: u128) -> u128 {
    now.saturating_add(30_000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_receipt_admission_rule(receipt, event, result)))]
pub fn allocated_receipt_admission(
    receipt: &ReceiptFields<'_>,
    event: &ReceiptEvent<'_>,
) -> Result<u64, TransportError> {
    let Some(accepted) = outbox_decimal(receipt.accepted_at) else {
        return Err(TransportError::Invalid);
    };
    if !allocated_wire_id(receipt.receipt_id)
        || receipt.event_id != event.event_id
        || receipt.stream_id != event.stream_id
    {
        return Err(TransportError::Conflict);
    }
    Ok(accepted)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_receipt_binding_rule(
    receipt, event, accepted, latest, result,
)))]
pub fn allocated_receipt_binding(
    receipt: &ReceiptFields<'_>,
    event: &ReceiptEvent<'_>,
    accepted: u64,
    latest: u128,
) -> Result<(), TransportError> {
    let Some(sequence) = outbox_decimal(receipt.sequence) else {
        return Err(TransportError::Invalid);
    };
    if sequence != event.sequence
        || receipt.digest != event.digest
        || accepted < event.produced_at
        || accepted as u128 > latest
    {
        return Err(TransportError::Conflict);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_receipt_decision_rule(receipt, event, now, result)))]
pub fn allocated_receipt_decision(
    receipt: &ReceiptFields<'_>,
    event: &ReceiptEvent<'_>,
    now: u128,
) -> Result<(), TransportError> {
    let latest = receipt_latest(now);
    let accepted = allocated_receipt_admission(receipt, event)?;
    allocated_receipt_binding(receipt, event, accepted, latest)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocatedCursorHeader<'a> {
    pub stream: &'a str,
    pub contiguous: &'a str,
    pub validated: &'a str,
    pub highest: &'a str,
    pub head: Option<&'a str>,
    pub validated_head: Option<&'a str>,
    pub missing_count: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocatedCursorBounds {
    pub contiguous: u64,
    pub validated: u64,
    pub highest: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_cursor_head_rule(position, head, result)))]
pub fn allocated_cursor_head(position: u64, head: Option<&str>) -> bool {
    match head {
        Some(value) => position > 0 && digest(value),
        None => position == 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_cursor_header_rule(cursor, stream, result)))]
pub fn allocated_cursor_header(
    cursor: &AllocatedCursorHeader<'_>,
    stream: &str,
) -> Option<AllocatedCursorBounds> {
    let contiguous = outbox_decimal(cursor.contiguous)?;
    let validated = outbox_decimal(cursor.validated)?;
    let highest = outbox_decimal(cursor.highest)?;
    if cursor.stream != stream
        || !allocated_wire_id(stream)
        || validated > contiguous
        || contiguous > highest
        || !allocated_cursor_head(contiguous, cursor.head)
        || !allocated_cursor_head(validated, cursor.validated_head)
        || (validated == contiguous && !same_outbox_text(cursor.validated_head, cursor.head))
        || cursor.missing_count > 512
    {
        return None;
    }
    Some(AllocatedCursorBounds {
        contiguous,
        validated,
        highest,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingRange {
    pub from: String,
    pub through: String,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_cursor_ranges_rule(contiguous, highest, ranges@, result)))]
pub fn allocated_cursor_ranges(contiguous: u64, highest: u64, ranges: &[MissingRange]) -> bool {
    let mut previous = contiguous;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ranges.len(),
            previous as int == allocated_cursor_previous(contiguous, ranges@, index as int),
            forall |i: int| 0 <= i < index ==> #[trigger] allocated_raw_range_at(contiguous, highest, ranges@, i),
        decreases ranges.len() - index,
    ))]
    while index < ranges.len() {
        let range = &ranges[index];
        let first = outbox_decimal(range.from.as_str());
        let last = outbox_decimal(range.through.as_str());
        let (Some(first), Some(last)) = (first, last) else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!allocated_raw_range_at(contiguous, highest, ranges@, index as int)); }
            return false;
        };
        if !(previous < first && first <= last && last <= highest) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!allocated_raw_range_at(contiguous, highest, ranges@, index as int)); }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(allocated_raw_range_at(contiguous, highest, ranges@, index as int)); }
        previous = last;
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub stream_id: String,
    pub contiguous_sequence: String,
    pub validated_sequence: String,
    pub highest_sequence: String,
    pub head_digest: Option<String>,
    pub validated_head_digest: Option<String>,
    pub missing_ranges: Vec<MissingRange>,
}

impl Cursor {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_cursor_rule(self, stream, result)))]
    pub fn validate(&self, stream: &str) -> Result<u64, TransportError> {
        let header = AllocatedCursorHeader {
            stream: &self.stream_id,
            contiguous: &self.contiguous_sequence,
            validated: &self.validated_sequence,
            highest: &self.highest_sequence,
            head: match &self.head_digest {
                Some(value) => Some(value.as_str()),
                None => None,
            },
            validated_head: match &self.validated_head_digest {
                Some(value) => Some(value.as_str()),
                None => None,
            },
            missing_count: self.missing_ranges.len(),
        };
        let bounds = allocated_cursor_header(&header, stream).ok_or(TransportError::Invalid)?;
        if !allocated_cursor_ranges(bounds.contiguous, bounds.highest, &self.missing_ranges) {
            return Err(TransportError::Invalid);
        }
        Ok(bounds.contiguous)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_wire_integer_rule(value.spec_bytes(), result)))]
pub fn allocated_wire_integer(value: &str) -> Result<u64, TransportError> {
    outbox_decimal(value).ok_or(TransportError::Invalid)
}
