//! Receipt replay and admission decisions shared by the deletion stores.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("store_policy_spec.rs");

/// The two identities that bind an existing receipt lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptLeaseIdentity<'a> {
    pub token: &'a str,
    pub fence: u64,
}

/// A retained lease must keep the token and fence of the receipt being replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_lease_rule(expected_token, current_fence, proposed, result)))]
pub fn receipt_lease_matches(
    expected_token: Option<&str>,
    current_fence: Option<u64>,
    proposed: Option<ReceiptLeaseIdentity<'_>>,
) -> bool {
    match proposed {
        None => true,
        Some(lease) => {
            current_fence == Some(lease.fence)
                && matches!(expected_token, Some(token) if token == lease.token)
        }
    }
}

/// The durable identity and ordinal of one receipt audit event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptAuditIdentity<'a> {
    pub deletion_id: &'a str,
    pub sequence: u64,
}

/// Admit exactly one contiguous audit sequence for the receipt being replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_audit_sequence_rule(id, previous, next, events@, result)))]
pub fn receipt_audit_sequence_matches(
    id: &str,
    previous: u64,
    next: u64,
    events: &[ReceiptAuditIdentity<'_>],
) -> bool {
    if previous.checked_add(events.len() as u64) != Some(next) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= events.len(), next as int == previous as int + events.len(),
            forall|i: int| 0 <= i < index ==> receipt_event_at(id, previous, i, #[trigger] events@[i]),
        decreases events.len() - index
    ))]
    while index < events.len() {
        let event = &events[index];
        if event.deletion_id != id || event.sequence != previous + index as u64 + 1 {
            return false;
        }
        index += 1;
    }
    true
}

/// An exact owner/key replay takes precedence over another active receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_reuse_rule(replayed, active, result)))]
pub fn existing_erasure_receipt<T>(replayed: Option<T>, active: Option<T>) -> Option<T> {
    match replayed {
        Some(receipt) => Some(receipt),
        None => active,
    }
}

/// A receipt header either supplies the exact stored ID or refuses before decoding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptHeader<I> {
    Decode(I),
    UnsupportedSchema,
    MissingIdentity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_header_rule(schema, expected, id, result)))]
pub fn plan_receipt_header<I>(
    schema: Option<i64>,
    expected: i64,
    id: Option<I>,
) -> ReceiptHeader<I> {
    if schema != Some(expected) {
        return ReceiptHeader::UnsupportedSchema;
    }
    match id {
        Some(id) => ReceiptHeader::Decode(id),
        None => ReceiptHeader::MissingIdentity,
    }
}

/// Extract every replay key in stored order or refuse the entire malformed array.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_key_projection_rule(observed@, result)))]
pub fn project_replay_keys(observed: &[Option<&str>]) -> Option<Vec<String>> {
    let mut keys = Vec::with_capacity(observed.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(), keys@.len() == index,
            forall|i: int| 0 <= i < index ==> (#[trigger] observed@[i]).is_some()
                && keys@[i]@ == observed@[i]->Some_0@,
        decreases observed.len() - index
    ))]
    while index < observed.len() {
        let key = observed[index]?;
        keys.push(key.to_owned());
        index += 1;
    }
    Some(keys)
}

/// A claim bypasses old lease-token authorization only after the store admitted it as a due claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_write_authority_rule(claimed, stored, presented, result)))]
pub fn receipt_write_authority(
    claimed: bool,
    stored: Option<&str>,
    presented: Option<&str>,
) -> bool {
    claimed
        || match (stored, presented) {
            (None, None) => true,
            (Some(stored), Some(presented)) => stored == presented,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptLeaseTime {
    Live,
    Stale,
    Malformed,
}

/// A malformed timestamp is refused before applying the running-state and live-expiry gates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_lease_time_rule(running, before_expiry, result)))]
pub fn receipt_lease_time(running: bool, before_expiry: Option<bool>) -> ReceiptLeaseTime {
    match before_expiry {
        None => ReceiptLeaseTime::Malformed,
        Some(true) if running => ReceiptLeaseTime::Live,
        Some(_) => ReceiptLeaseTime::Stale,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptReadback<P> {
    Different,
    ExactWithoutProgress,
    ReadProgress(P),
}

/// Read progress only for an exactly matching record, with the exact intended checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_readback_rule(record_matches, expected_progress, result)))]
pub fn plan_receipt_readback<P>(
    record_matches: bool,
    expected_progress: Option<P>,
) -> ReceiptReadback<P> {
    match (record_matches, expected_progress) {
        (false, _) => ReceiptReadback::Different,
        (true, None) => ReceiptReadback::ExactWithoutProgress,
        (true, Some(progress)) => ReceiptReadback::ReadProgress(progress),
    }
}

/// The maximum key prefers a live receipt, then the latest stored request timestamp and greatest receipt ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_rank_rule(active, requested, id, result)))]
pub fn receipt_rank<'a>(active: bool, requested: &'a str, id: &'a str) -> (bool, &'a str, &'a str) {
    (active, requested, id)
}

/// A decoded receipt is released only if its durable and active identity agree.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DecodedReceipt<T> {
    Malformed,
    InconsistentIdentity,
    Read(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_decode_rule(observed, result)))]
pub fn plan_decoded_receipt<T>(observed: Option<(T, bool)>) -> DecodedReceipt<T> {
    match observed {
        None => DecodedReceipt::Malformed,
        Some((_, false)) => DecodedReceipt::InconsistentIdentity,
        Some((receipt, true)) => DecodedReceipt::Read(receipt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptEnvelope<'a> {
    pub id: &'a str,
    pub schema_version: i64,
    pub request_keys: &'a [String],
    pub expiry: Option<&'a str>,
}

/// Bind the BSON index identity, schema, ordered key digests, and expiry to the original receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_envelope_rule(id, schema, keys, expiry, result)))]
pub fn receipt_envelope<'a>(
    id: &'a str,
    schema: i64,
    keys: &'a [String],
    expiry: Option<&'a str>,
) -> ReceiptEnvelope<'a> {
    ReceiptEnvelope {
        id,
        schema_version: schema,
        request_keys: keys,
        expiry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_lookup_rule(owner, stored, active, active_only, result)))]
pub fn receipt_lookup_matches(owner: &str, stored: &str, active: bool, active_only: bool) -> bool {
    owner == stored && (active || !active_only)
}

/// The durable evidence required by the receipt status being written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptWriteEvidence<C, T> {
    NoCheckpoint,
    SaveProgress(C),
    ValidateCompletion { checkpoint: C, committed_at: T },
    InvalidCompletion,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_write_evidence_rule(
    completed, checkpoint, committed_at, result
)))]
pub fn plan_receipt_write_evidence<C, T>(
    completed: bool,
    checkpoint: Option<C>,
    committed_at: Option<T>,
) -> ReceiptWriteEvidence<C, T> {
    if completed {
        match (checkpoint, committed_at) {
            (Some(checkpoint), Some(committed_at)) => ReceiptWriteEvidence::ValidateCompletion {
                checkpoint,
                committed_at,
            },
            _ => ReceiptWriteEvidence::InvalidCompletion,
        }
    } else {
        match checkpoint {
            Some(checkpoint) => ReceiptWriteEvidence::SaveProgress(checkpoint),
            None => ReceiptWriteEvidence::NoCheckpoint,
        }
    }
}

/// Distinguish missing terminal evidence from an ordinary receipt with optional progress.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptReadbackEvidence<C, T> {
    Ordinary(Option<C>),
    Completed { checkpoint: C, committed_at: T },
    MissingCheckpoint,
    MissingCompletionTime(C),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_readback_evidence_rule(
    completed, checkpoint, committed_at, result
)))]
pub fn plan_receipt_readback_evidence<C, T>(
    completed: bool,
    checkpoint: Option<C>,
    committed_at: Option<T>,
) -> ReceiptReadbackEvidence<C, T> {
    if !completed {
        return ReceiptReadbackEvidence::Ordinary(checkpoint);
    }
    match (checkpoint, committed_at) {
        (None, _) => ReceiptReadbackEvidence::MissingCheckpoint,
        (Some(checkpoint), None) => ReceiptReadbackEvidence::MissingCompletionTime(checkpoint),
        (Some(checkpoint), Some(committed_at)) => ReceiptReadbackEvidence::Completed {
            checkpoint,
            committed_at,
        },
    }
}
