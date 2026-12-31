//! Qualification of retained credential maintenance and delivery.
use std::cmp::Ordering;

use cma_sandbox_domain::status::SandboxStatus;
use cma_types::content_digest::order::compare;

use crate::credential_material_rules::{
    credential_authority_identity_matches, material_owner, CredentialAuthorityIdentity,
    CredentialSourceIdentity, MaterialOwner,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_rules_spec.rs");

// Rule — Select the original pending scope only for the exact unleased managed generation with an unused key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_replacement_rule(lease, source, generation, pending, previous_key, result)))]
pub fn pending_replacement<'a, L>(
    lease: Option<&L>,
    source: CredentialSourceIdentity<'_>,
    generation: u64,
    pending: Option<CredentialAuthorityIdentity<'a>>,
    previous_key: Option<&str>,
) -> Option<&'a str> {
    let Some(pending) = pending else {
        return None;
    };
    if lease.is_none()
        && matches!(
            source,
            CredentialSourceIdentity::Managed | CredentialSourceIdentity::ManagedConnection { .. }
        )
        && generation == pending.generation
        && previous_key != Some(pending.provider_key_id)
    {
        Some(pending.grant_fingerprint)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CredentialDeliveryEvidence<'a, R> {
    pub status: SandboxStatus,
    pub runtime: Option<&'a R>,
    pub generation: u64,
    pub pending: Option<CredentialAuthorityIdentity<'a>>,
    pub previous_key: Option<&'a str>,
    pub updated_at: &'a [u8],
}

// Rule — Return the original runtime only for the exact current pending authority, unused key and nondecreasing timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_delivery_rule(evidence, supplied, at, result)))]
pub fn credential_delivery<'a, R>(
    evidence: CredentialDeliveryEvidence<'a, R>,
    supplied: CredentialAuthorityIdentity<'_>,
    at: &[u8],
) -> Option<&'a R> {
    if !matches!(evidence.status, SandboxStatus::Active) {
        return None;
    }
    let Some(runtime) = evidence.runtime else {
        return None;
    };
    let Some(pending) = evidence.pending else {
        return None;
    };
    if !credential_authority_identity_matches(pending, supplied)
        || evidence.generation != supplied.generation
        || evidence.previous_key == Some(supplied.provider_key_id)
    {
        return None;
    }
    let order = compare(at, evidence.updated_at);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use cma_types::content_digest::order::{first_difference, lex_less, symbol};
        let proposed = at@;
        let retained = evidence.updated_at@;
        if !(order is Less) && lex_less(proposed, retained) {
            let i = choose|i: int| first_difference(proposed, retained, i);
            if order is Equal {
                assert(proposed == retained);
                assert(symbol(proposed, i) == symbol(retained, i));
            } else {
                let j = choose|j: int| first_difference(retained, proposed, j);
                if i < j {
                    assert(symbol(retained, i) == symbol(proposed, i));
                } else if j < i {
                    assert(symbol(proposed, j) == symbol(retained, j));
                }
            }
            assert(false);
        }
    }
    match order {
        Ordering::Less => None,
        Ordering::Equal | Ordering::Greater => Some(runtime),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CredentialPublication<'a> {
    Managed(Option<&'a str>),
    Supplied(&'a str),
    MissingPrevious,
}

// Rule — Choose the original managed or supplied publication route with the exact previous key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_publication_rule(source, previous_key, result)))]
pub fn credential_publication<'a>(
    source: CredentialSourceIdentity<'_>,
    previous_key: Option<&'a str>,
) -> CredentialPublication<'a> {
    match source {
        CredentialSourceIdentity::Managed | CredentialSourceIdentity::ManagedConnection { .. } => {
            CredentialPublication::Managed(previous_key)
        }
        CredentialSourceIdentity::Provided { .. } | CredentialSourceIdentity::Binding { .. } => {
            match previous_key {
                Some(key) => CredentialPublication::Supplied(key),
                None => CredentialPublication::MissingPrevious,
            }
        }
    }
}

// Rule — Supplied delivery removes only debt naming the exact previous provider key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_retains_debt_rule(previous_key, debt_key, result)))]
pub fn credential_retains_debt(previous_key: &str, debt_key: &str) -> bool {
    previous_key != debt_key
}

// Rule — A credential can be delivered only under the exact recorded effective grant scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_scope_rule(pending_scope, effective_scope, result)))]
pub fn credential_scope(pending_scope: &str, effective_scope: &str) -> bool {
    pending_scope == effective_scope
}

// Rule — Independent active rotation uses a positive credential custody generation as its wire fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotation_generation_rule(generation, result)))]
pub fn rotation_generation(generation: u64) -> Option<u64> {
    if generation == 0 {
        None
    } else {
        Some(generation)
    }
}

// Rule — Sandbox publication must advance to the next revision or refuse at the maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_revision_rule(revision, result)))]
pub fn credential_revision(revision: u64) -> Option<u64> {
    revision.checked_add(1)
}

// Rule — A managed pending credential must expire strictly after the current clock plus the required margin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_delivery_valid_rule(now, expires, margin, result)))]
pub fn managed_delivery_valid(now: u64, expires: Option<u64>, margin: u64) -> bool {
    match expires {
        Some(expiry) => expiry > now.saturating_add(margin),
        None => false,
    }
}

// Rule — Rotate at the earlier of maximum age or expiry minus margin, refusing any unrepresentable timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_rotation_due_rule(issued, expiration, age, margin, result)))]
// The explicit checked branches allow Verus to verify each overflow refusal.
#[allow(clippy::question_mark)]
pub fn credential_rotation_due(issued: u64, expiration: u64, age: u64, margin: u64) -> Option<u64> {
    let age_due = match issued.checked_add(age) {
        Some(value) => value,
        None => return None,
    };
    let expiry_due = match expiration.checked_sub(margin) {
        Some(value) => value,
        None => return None,
    };
    Some(age_due.min(expiry_due))
}

// Rule — A rotation receiver must identify the retained Sandbox, runtime generation and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_rotation_receiver_rule(sandbox, stored, observed, result)))]
pub fn credential_rotation_receiver(
    sandbox: &str,
    stored: (Option<u64>, Option<&str>),
    observed: (&str, u64, &str),
) -> bool {
    sandbox == observed.0 && stored.0 == Some(observed.1) && stored.1 == Some(observed.2)
}

// Rule — Commit rotation only on an installed receipt for the exact sent fence and operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_rotation_receipt_rule(sent, received, installed, result)))]
pub fn credential_rotation_receipt(
    sent: (u64, &str),
    received: (u64, &str),
    installed: bool,
) -> bool {
    sent.0 == received.0 && sent.1 == received.1 && installed
}

// Rule — A displaced credential can be replaced only after reading back its exact custody record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures displaced_credential_readback_rule(observed, expected, result)))]
pub fn displaced_credential_readback(
    observed: Option<(MaterialOwner<'_>, CredentialAuthorityIdentity<'_>)>,
    expected: (MaterialOwner<'_>, CredentialAuthorityIdentity<'_>),
) -> bool {
    match observed {
        Some((owner, authority)) => {
            material_owner(owner, expected.0)
                && credential_authority_identity_matches(authority, expected.1)
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CredentialMaintenance<'a, P, D> {
    Idle,
    Clean(&'a D),
    Issue(Option<&'a P>),
    Deliver(&'a P),
    CheckRotation,
}

// Rule — Preserve the original pending credential and first debt while choosing the next maintenance effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_maintenance_rule(source, replaced, pending, debt, current, scope_floor, result)))]
pub fn credential_maintenance<'a, P, D>(
    source: CredentialSourceIdentity<'_>,
    replaced: bool,
    pending: Option<&'a P>,
    debt: Option<&'a D>,
    current: Option<u64>,
    scope_floor: u64,
) -> CredentialMaintenance<'a, P, D> {
    use CredentialMaintenance::*;

    if let Some(pending) = pending {
        return if replaced {
            Issue(Some(pending))
        } else {
            Deliver(pending)
        };
    }
    let managed = matches!(
        source,
        CredentialSourceIdentity::Managed | CredentialSourceIdentity::ManagedConnection { .. }
    );
    if managed {
        if let Some(debt) = debt {
            return Clean(debt);
        }
    }
    if replaced {
        return Issue(None);
    }
    if !managed {
        return Idle;
    }
    match current {
        None => Issue(None),
        Some(generation) if scope_floor > 0 && generation <= scope_floor => Issue(None),
        Some(_) => CheckRotation,
    }
}

// Rule — A recorded rotation time at or before the observed clock is due.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_rotation_clock_rule(due, now, result)))]
pub fn credential_rotation_clock(due: Option<(u64, u32)>, now: Option<(u64, u32)>) -> bool {
    match (due, now) {
        (Some((seconds, nanos)), Some(now)) => {
            seconds < now.0 || seconds == now.0 && nanos <= now.1
        }
        _ => false,
    }
}
