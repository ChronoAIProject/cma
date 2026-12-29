//! Pure decisions for retained creation outcome evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("creation_evidence_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

/// A persisted Sandbox ID uses the server namespace and a bounded ASCII suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_sandbox_id(id, r)))]
pub fn valid_sandbox_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 5
        || bytes.len() > 68
        || bytes[0] != b's'
        || bytes[1] != b'b'
        || bytes[2] != b'x'
        || bytes[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() >= 5, bytes.len() <= 68,
            sandbox_namespace(bytes@), 4 <= index <= bytes.len(),
            forall |i: int| 4 <= i < index ==> sandbox_id_character(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'a'..=b'z').contains(&byte)
            || (b'A'..=b'Z').contains(&byte)
            || byte.is_ascii_digit()
            || byte == b'_'
            || byte == b'-')
        {
            proof! {
                let position = index as int;
                assert(!sandbox_id_character(bytes@[position]));
                assert(!(forall |i: int| 4 <= i < bytes@.len() ==>
                    sandbox_id_character(#[trigger] bytes@[i]))) by {
                    if forall |i: int| 4 <= i < bytes@.len() ==>
                        sandbox_id_character(#[trigger] bytes@[i])
                    {
                        assert(sandbox_id_character(bytes@[position]));
                    }
                }
            }
            return false;
        }
        index += 1;
    }
    true
}

/// A durable created row may publish the Sandbox ID. An Agent bootstrap
/// additionally needs its retained operation linkage.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_publishable(id, sandbox_only, linked, r)))]
pub fn permits_created(id: &str, sandbox_only: bool, linked: bool) -> bool {
    valid_sandbox_id(id) && (sandbox_only || linked)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingEvidence {
    InProgress,
    RecoveryRequired,
    InvalidOperationStatus,
}

/// Interpret the linked Agent lifecycle status of a still-pending creation proof.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_linked_pending(status, r)))]
pub fn linked_pending(status: &str) -> PendingEvidence {
    if status == "queued"
        || status == "running"
        || status == "ready"
        || status == "waiting_for_connection"
    {
        PendingEvidence::InProgress
    } else if status == "failed" {
        PendingEvidence::RecoveryRequired
    } else {
        PendingEvidence::InvalidOperationStatus
    }
}

/// An unlinked proof remains in progress only while its lease strictly covers the read time.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures creation_unlinked_pending(lease_until_ms, now_ms, r)))]
pub fn unlinked_pending(lease_until_ms: i64, now_ms: i64) -> bool {
    lease_until_ms > now_ms
}
