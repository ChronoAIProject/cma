//! Stored authority for a retained Sandbox reopening.

use crate::agent_access_requests::owner_authority::begins_with;
use crate::rules::lower_hex_64;
use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiptEnvelope<'a> {
    pub version: u32,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub predecessor: u64,
    pub revision: u64,
    pub key: &'a [u8],
    pub snapshot: &'a [u8],
    pub result: &'a [u8],
    pub accepted_at: Option<u64>,
    /// Whether the operation that the receipt names has authority over this parent.
    pub authorized: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiptParent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiptLease<'a> {
    pub operation: &'a str,
    pub origin: u64,
    pub kind: MajorOpKind,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredFence {
    Absent,
    Long(i64),
    Other,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InvalidStoredFence;

/// An absent field represents older records. A present fence is a positive BSON Int64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_reopen_fence_rule(stored, result)))]
pub fn stored_reopen_fence(stored: StoredFence) -> Result<Option<u64>, InvalidStoredFence> {
    match stored {
        StoredFence::Absent => Ok(None),
        StoredFence::Long(value) if value > 0 => Ok(Some(value as u64)),
        _ => Err(InvalidStoredFence),
    }
}

/// Authorize only version 1 evidence for this exact parent, a completed revision and an operation with authority.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_envelope_rule(receipt, parent, allowed)))]
pub fn reopen_envelope(receipt: ReceiptEnvelope<'_>, parent: ReceiptParent<'_>) -> bool {
    receipt.version == 1
        && receipt.sandbox == parent.sandbox
        && receipt.owner == parent.owner
        && receipt.predecessor.checked_add(1) == Some(receipt.revision)
        && receipt.revision <= parent.revision
        && lower_hex_64(receipt.key)
        && lower_hex_64(receipt.snapshot)
        && lower_hex_64(receipt.result)
        && receipt.accepted_at.is_some()
        && receipt.authorized
}

/// Locate the start of the numbered fence after the last colon beyond the prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(offset => ensures reopen_numbered_suffix_rule(value@, prefix@, offset)))]
pub fn reopen_numbered_suffix(value: &[u8], prefix: &[u8]) -> Option<usize> {
    if !begins_with(value, prefix) {
        return None;
    }
    let mut offset = value.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            prefix.len() <= offset <= value.len(),
            crate::agent_access_requests::owner_authority::authority_prefix_matches(value@, prefix@, true),
            forall |i: int| offset <= i < value.len() ==> value@[i] != b':',
        decreases offset - prefix.len()
    ))]
    while offset > prefix.len() {
        if value[offset - 1] == b':' {
            return Some(offset);
        }
        offset -= 1;
    }
    None
}

/// A canonical numbered receipt binds the current revive or a strictly earlier origin.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_numbered_authority_rule(
    operation, canonical, fence, admitted, receipt_revision, parent_revision, lease, allowed,
)))]
pub fn reopen_numbered_authority(
    operation: &str,
    canonical: &str,
    fence: u64,
    admitted: Option<u64>,
    receipt_revision: u64,
    parent_revision: u64,
    lease: Option<ReceiptLease<'_>>,
) -> bool {
    if fence == 0
        || matches!(admitted, Some(expected) if expected != fence)
        || operation != canonical
    {
        return false;
    }
    let Some(lease) = lease else {
        return false;
    };
    if lease.operation == operation {
        matches!(lease.kind, MajorOpKind::ReviveSandbox) && lease.origin == fence
    } else {
        receipt_revision < parent_revision && lease.origin > fence
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HistoricalAuthority<'a> {
    pub operation: &'a str,
    pub canonical: &'a str,
    pub generation: u64,
    pub next_authority: u64,
    pub receipt_revision: u64,
    pub parent_revision: u64,
}

/// A historical receipt belongs to the pre-fence generation and cannot shadow a numbered lease.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_historical_authority_rule(
    history, admitted, lease, numbered_lease, allowed,
)))]
pub fn reopen_historical_authority(
    history: HistoricalAuthority<'_>,
    admitted: Option<u64>,
    lease: Option<ReceiptLease<'_>>,
    numbered_lease: Option<&str>,
) -> bool {
    if admitted.is_some()
        || history.generation == 0
        || history.generation >= history.next_authority
        || history.operation != history.canonical
        || (history.receipt_revision >= history.parent_revision
            && history.generation.checked_add(1) != Some(history.next_authority))
    {
        return false;
    }
    match lease {
        None => true,
        Some(lease) => {
            !matches!(numbered_lease, Some(numbered) if numbered == lease.operation)
                && (lease.operation != history.operation
                    || matches!(lease.kind, MajorOpKind::ReviveSandbox))
        }
    }
}

/// Decode a positive Rust unsigned decimal suffix with the original optional plus.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures reopen_decimal_rule(bytes@, value)))]
pub fn reopen_decimal(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    let start = if bytes[0] == b'+' { 1 } else { 0 };
    let mut position = start;
    let mut value = 0u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes.len() > 0,
            start as int == numeral_start(bytes@, 0),
            start <= position <= bytes.len(),
            value as nat == numeral_value(bytes@, start as int, position as int),
            forall |i: int| start <= i < position ==> decimal_digit(#[trigger] bytes@[i]),
        decreases bytes.len() - position
    ))]
    while position < bytes.len() {
        let byte = bytes[position];
        if !byte.is_ascii_digit() {
            return None;
        }
        let next = u128::from(value) * 10 + u128::from(byte - b'0');
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(numeral_value(bytes@, start as int, position as int + 1) == next);
        }
        if next > u128::from(u64::MAX) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn numeral_value_grows(bytes: Seq<u8>, start: int, split: int, end: int)
                    requires 0 <= start <= split <= end <= bytes.len(),
                    ensures numeral_value(bytes, start, split) <= numeral_value(bytes, start, end),
                    decreases end - split,
                {
                    if split < end {
                        numeral_value_grows(bytes, start, split, end - 1);
                    }
                }
                numeral_value_grows(bytes@, start as int, position as int + 1, bytes@.len() as int);
            }
            return None;
        }
        value = next as u64;
        position += 1;
    }
    if value == 0 {
        None
    } else {
        Some(value)
    }
}
