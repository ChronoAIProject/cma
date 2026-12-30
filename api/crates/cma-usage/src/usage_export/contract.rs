use super::{EvidenceError, FrozenUsageEvent, TransportError};
use crate::completeness_contract::digest;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("contract_spec.rs");

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub receipt_id: String,
    pub event_id: String,
    pub stream_id: String,
    pub sequence: String,
    pub payload_digest: String,
    pub accepted_at_ms: String,
    pub custody: Custody,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Custody {
    Persisted,
}

impl Receipt {
    // formal: blocked — SystemTime supplies the clock. export_id checks receipt spelling. receipt_decision proves custody and refusal order on those inputs. | export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    pub fn validate(&self, event: &FrozenUsageEvent) -> Result<(), TransportError> {
        let latest = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| TransportError::Invalid)?
            .as_millis()
            .saturating_add(30_000);
        let identity_matches = export_id(&self.receipt_id)
            && self.event_id == event.event_id
            && self.stream_id == event.stream_id;
        receipt_decision(
            integer(&self.accepted_at_ms).ok(),
            identity_matches,
            integer(&self.sequence).ok(),
            event.sequence,
            self.payload_digest == event.digest,
            event.produced_at_ms,
            latest,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_decision_rule(
    accepted, identity_matches, sequence, event_sequence, digest_matches, produced_at, latest, result
)))]
pub fn receipt_decision(
    accepted: Option<u64>,
    identity_matches: bool,
    sequence: Option<u64>,
    event_sequence: u64,
    digest_matches: bool,
    produced_at: u64,
    latest: u128,
) -> Result<(), TransportError> {
    let Some(accepted) = accepted else {
        return Err(TransportError::Invalid);
    };
    if !identity_matches {
        return Err(TransportError::Conflict);
    }
    let Some(sequence) = sequence else {
        return Err(TransportError::Invalid);
    };
    if sequence != event_sequence
        || !digest_matches
        || accepted < produced_at
        || accepted as u128 > latest
    {
        return Err(TransportError::Conflict);
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletenessReceipt {
    pub statement_id: String,
    pub receipt_id: String,
    pub statement_digest: String,
    pub accepted_at_ms: String,
    pub custody: String,
}

impl CompletenessReceipt {
    // formal: blocked — String projections supply the bindings to completeness_custody, which proves acceptance. The UUID and decimal checks are verified separately. | export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    pub fn validates(&self, statement_id: &str, statement_digest: &str) -> bool {
        completeness_custody(
            self.statement_id == statement_id,
            self.statement_digest == statement_digest,
            self.custody == "persisted",
            export_id(&self.receipt_id),
            integer(&self.accepted_at_ms).ok(),
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completeness_custody_rule(
    id_matches, digest_matches, persisted, receipt_id_valid, accepted, result
)))]
pub fn completeness_custody(
    id_matches: bool,
    digest_matches: bool,
    persisted: bool,
    receipt_id_valid: bool,
    accepted: Option<u64>,
) -> bool {
    id_matches
        && digest_matches
        && persisted
        && receipt_id_valid
        && matches!(accepted, Some(at) if at > 0)
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingRange {
    pub from: String,
    pub through: String,
}

impl Cursor {
    // formal: core — String and collection projections supply the normalized inputs. cursor_header and cursor_ranges verify the watermarks and the complete range order. | export_receipt_and_cursor_refuse_malformed_or_unbound_evidence
    pub fn validate(&self, stream: &str) -> Result<u64, TransportError> {
        let contiguous = integer(&self.contiguous_sequence)?;
        let validated = integer(&self.validated_sequence)?;
        let high = integer(&self.highest_sequence)?;
        if !cursor_header(
            self.stream_id == stream,
            export_id(stream),
            validated,
            contiguous,
            high,
            self.head_digest.as_deref().map(digest),
            self.validated_head_digest.as_deref().map(digest),
            self.validated_head_digest == self.head_digest,
            self.missing_ranges.len(),
        ) {
            return Err(TransportError::Invalid);
        }
        let ranges: Vec<_> = self
            .missing_ranges
            .iter()
            .map(|range| Some((integer(&range.from).ok()?, integer(&range.through).ok()?)))
            .collect();
        if !cursor_ranges(contiguous, high, &ranges) {
            return Err(TransportError::Invalid);
        }
        Ok(contiguous)
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_header_rule(
    stream_matches, stream_valid, validated, contiguous, high,
    custody_valid, validation_valid, same_head, ranges, result
)))]
pub fn cursor_header(
    stream_matches: bool,
    stream_valid: bool,
    validated: u64,
    contiguous: u64,
    high: u64,
    custody_valid: Option<bool>,
    validation_valid: Option<bool>,
    same_head: bool,
    ranges: usize,
) -> bool {
    stream_matches
        && stream_valid
        && validated <= contiguous
        && contiguous <= high
        && match custody_valid {
            None => contiguous == 0,
            Some(valid) => contiguous > 0 && valid,
        }
        && match validation_valid {
            None => validated == 0,
            Some(valid) => validated > 0 && valid,
        }
        && (validated != contiguous || same_head)
        && ranges <= 512
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_range_rule(previous, first, last, high, result)))]
pub fn missing_range(previous: u64, first: u64, last: u64, high: u64) -> bool {
    first > previous && first <= last && last <= high
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_ranges_rule(contiguous, high, ranges@, result)))]
pub fn cursor_ranges(contiguous: u64, high: u64, ranges: &[Option<(u64, u64)>]) -> bool {
    let mut previous = contiguous;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= ranges.len(),
            if index == 0 { previous == contiguous }
                else { ranges@[index as int - 1] matches Some(pair) && pair.1 == previous },
            forall |i: int| 0 <= i < index ==> valid_range_at(contiguous, high, ranges@, i),
        decreases ranges.len() - index
    ))]
    while index < ranges.len() {
        let Some((first, last)) = ranges[index] else {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!valid_range_at(contiguous, high, ranges@, index as int));
            }
            return false;
        };
        if !missing_range(previous, first, last, high) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!valid_range_at(contiguous, high, ranges@, index as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(valid_range_at(contiguous, high, ranges@, index as int));
        }
        previous = last;
        index += 1;
    }
    true
}

/// The wire uses canonical unsigned decimal text bounded by signed BSON storage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures integer_rule(value.spec_bytes(), result)))]
pub fn integer(value: &str) -> Result<u64, TransportError> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return Err(TransportError::Invalid);
    }
    let mut prefix = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == value.spec_bytes(),
            index <= bytes.len(),
            bytes.len() > 0,
            bytes.len() == 1 || bytes@[0] != b'0',
            prefix <= i64::MAX,
            prefix as int == decimal_prefix(bytes@, index as int),
            forall |i: int| 0 <= i < index ==> decimal_byte(#[trigger] bytes@[i]),
            forall |n: int| 0 <= n <= index ==>
                0 <= #[trigger] decimal_prefix(bytes@, n) <= i64::MAX,
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            return Err(TransportError::Invalid);
        }
        let next = prefix as u128 * 10 + (byte - b'0') as u128;
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(next as int == decimal_prefix(bytes@, index as int + 1));
        }
        if next > i64::MAX as u128 {
            return Err(TransportError::Invalid);
        }
        prefix = next as u64;
        index += 1;
    }
    Ok(prefix)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures signed_storage_rule(value, result)))]
#[allow(dead_code)]
pub fn signed_storage(value: u64) -> Result<i64, EvidenceError> {
    if value > i64::MAX as u64 {
        return Err(EvidenceError::Corrupt);
    }
    Ok(value as i64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_binding_rule(running, retains_home, runtime, home, result)))]
#[allow(dead_code)]
pub fn allocated_binding(running: bool, retains_home: bool, runtime: bool, home: bool) -> bool {
    (!running || runtime) && (!retains_home || home)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_sequence_rule(sequence, cutoff, now, result)))]
#[allow(dead_code)]
pub fn allocated_sequence(sequence: u64, cutoff: u64, now: u64) -> Result<u64, EvidenceError> {
    if now < cutoff || sequence >= i64::MAX as u64 {
        return Err(EvidenceError::Corrupt);
    }
    Ok(sequence + 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_millis_rule(seconds, result)))]
#[allow(dead_code)]
pub fn evidence_millis(seconds: u64) -> Result<u64, EvidenceError> {
    if seconds > (i64::MAX as u64) / 1000 {
        return Err(EvidenceError::Corrupt);
    }
    Ok(seconds * 1000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_header_rule(previous, cutoff, now, result)))]
#[allow(dead_code)]
pub fn allocated_header(
    previous: u64,
    cutoff: u64,
    now: u64,
) -> Result<(u64, u64, u64), EvidenceError> {
    let sequence = allocated_sequence(previous, cutoff, now)?;
    let observed_ms = evidence_millis(cutoff)?;
    let produced_ms = evidence_millis(now)?;
    Ok((sequence, observed_ms, produced_ms))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_gap_rule(tracking_start, capture_start, result)))]
#[allow(dead_code)]
pub fn historical_gap(tracking_start: u64, capture_start: u64) -> Option<(u64, u64)> {
    if tracking_start < capture_start {
        Some((tracking_start, capture_start))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_token_rule(token_len, result)))]
pub fn cursor_token(token_len: Option<usize>) -> bool {
    match token_len {
        None => true,
        Some(len) => len > 0 && len <= 4096,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_envelope_rule(payload_len, format, shadow, result)))]
#[allow(dead_code)]
pub fn outbox_envelope(payload_len: usize, format: bool, shadow: bool) -> bool {
    payload_len > 0 && payload_len <= 512 * 1024 && format && shadow
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_binding_rule(
    format, sequence, same_event, same_stream, same_sequence, same_digest, same_owner, same_sandbox, result
)))]
#[allow(dead_code)]
pub fn outbox_binding(
    format: bool,
    sequence: u64,
    same_event: bool,
    same_stream: bool,
    same_sequence: bool,
    same_digest: bool,
    same_owner: bool,
    same_sandbox: bool,
) -> bool {
    format
        && sequence > 0
        && same_event
        && same_stream
        && same_sequence
        && same_digest
        && same_owner
        && same_sandbox
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[allow(dead_code)]
pub struct RetainedStream {
    pub created: u64,
    pub tracking_start: u64,
    pub capture_start: u64,
    pub last_ended: u64,
    pub first_revision: u64,
    pub last_revision: u64,
    pub sequence: u64,
    pub previous_digest_valid: Option<bool>,
    pub projected_revision: Option<u64>,
}

#[allow(dead_code)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_stream_rule(stream, result)))]
pub fn retained_stream(stream: RetainedStream) -> bool {
    if stream.created > stream.tracking_start
        || stream.tracking_start > stream.capture_start
        || stream.capture_start > stream.last_ended
        || stream.last_ended > i64::MAX as u64 / 1000
        || stream.first_revision == 0
        || stream.first_revision > stream.last_revision
        || stream.last_revision > i64::MAX as u64
        || stream.sequence > i64::MAX as u64
    {
        return false;
    }
    let head_valid = match stream.previous_digest_valid {
        None => stream.sequence == 0,
        Some(valid) => stream.sequence != 0 && valid,
    };
    head_valid
        && match stream.projected_revision {
            None => true,
            Some(revision) => {
                stream.sequence >= 2
                    && stream.first_revision <= revision
                    && revision <= stream.last_revision
            }
        }
}

/// The export protocol checks the UUID version nibble and canonical spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_id_rule(value.spec_bytes(), result)))]
pub fn export_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), bytes.len() == 36, index <= 36,
            forall |i: int| 0 <= i < index ==> export_uuid_byte(i, #[trigger] bytes@[i]),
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_delay_rule(generation, retry_after, jitter, result)))]
pub fn retry_seconds(generation: i64, retry_after: Option<u64>, jitter: u8) -> u64 {
    let exponent = if (1..=8).contains(&generation) {
        (generation - 1) as u32
    } else {
        8
    };
    #[cfg(verus_keep_ghost)]
    proof! {
        retry_backoff(exponent);
    }
    let scale = 1_u64 << exponent;
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(scale == match exponent {
            0 => 1u64, 1 => 2, 2 => 4, 3 => 8, 4 => 16, 5 => 32, 6 => 64, 7 => 128, _ => 256,
        }) by (bit_vector)
            requires exponent <= 8, scale == 1u64 << exponent;
    }
    let delay = 5 * scale + u64::from(jitter) % 5;
    delay.max(retry_after.unwrap_or(0)).min(3600)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = "00000000-0000-4000-8000-000000000001";
    const PAYLOAD: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    #[test]
    fn receipt_retains_identity_and_decimal_refusal_order() {
        let event = FrozenUsageEvent {
            event_id: STREAM.into(),
            stream_id: STREAM.into(),
            namespace: "fixture".into(),
            sequence: 1,
            digest: PAYLOAD.into(),
            produced_at_ms: 17,
            payload: Vec::new(),
        };
        let mut receipt = Receipt {
            receipt_id: STREAM.into(),
            event_id: STREAM.into(),
            stream_id: STREAM.into(),
            sequence: "1".into(),
            payload_digest: PAYLOAD.into(),
            accepted_at_ms: "17".into(),
            custody: Custody::Persisted,
        };
        assert_eq!(receipt.validate(&event), Ok(()));
        receipt.sequence = "01".into();
        assert_eq!(receipt.validate(&event), Err(TransportError::Invalid));
        receipt.stream_id = "wrong".into();
        assert_eq!(receipt.validate(&event), Err(TransportError::Conflict));
        receipt.accepted_at_ms = "017".into();
        assert_eq!(receipt.validate(&event), Err(TransportError::Invalid));
    }

    #[test]
    fn cursor_requires_ordered_disjoint_ranges_within_the_high_water_mark() {
        let mut cursor = Cursor {
            stream_id: STREAM.into(),
            contiguous_sequence: "2".into(),
            validated_sequence: "1".into(),
            highest_sequence: "5".into(),
            head_digest: Some(PAYLOAD.into()),
            validated_head_digest: Some(PAYLOAD.into()),
            missing_ranges: vec![
                MissingRange {
                    from: "3".into(),
                    through: "4".into(),
                },
                MissingRange {
                    from: "5".into(),
                    through: "5".into(),
                },
            ],
        };
        assert_eq!(cursor.validate(STREAM), Ok(2));
        cursor.missing_ranges[1].from = "4".into();
        assert_eq!(cursor.validate(STREAM), Err(TransportError::Invalid));
        cursor.missing_ranges[1].from = "5".into();
        cursor.missing_ranges[1].through = "6".into();
        assert_eq!(cursor.validate(STREAM), Err(TransportError::Invalid));
        assert_eq!(integer("9223372036854775807"), Ok(i64::MAX as u64));
        assert_eq!(integer("9223372036854775808"), Err(TransportError::Invalid));
    }
}
