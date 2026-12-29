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
