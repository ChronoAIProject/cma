//! Order the linked billing and usage observations in account erasure preflight.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("preflight_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BillingReads {
    Skip,
    Usage,
    LinkedThenUsage,
}

#[cfg_attr(verus_keep_ghost, verus_spec(reads =>
    ensures erasure_preflight_billing_rule(billing_checked, no_sandboxes, reads),
))]
pub fn billing_reads(billing_checked: bool, no_sandboxes: bool) -> BillingReads {
    if billing_checked {
        BillingReads::Skip
    } else if no_sandboxes {
        BillingReads::Usage
    } else {
        BillingReads::LinkedThenUsage
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxPreflight {
    ArchiveHold,
    PhysicalHold,
    InspectLease { waiting: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_sandbox_preflight_rule(archive, remains, unfinished, next),
))]
pub fn sandbox_preflight(archive: bool, remains: bool, unfinished: bool) -> SandboxPreflight {
    if archive {
        SandboxPreflight::ArchiveHold
    } else if remains {
        SandboxPreflight::PhysicalHold
    } else {
        SandboxPreflight::InspectLease {
            waiting: unfinished,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LegacyCredentialProbe {
    Skip,
    Read,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_legacy_credentials_rule(sealed, next),
))]
pub fn legacy_credentials(sealed: bool) -> LegacyCredentialProbe {
    if sealed {
        LegacyCredentialProbe::Skip
    } else {
        LegacyCredentialProbe::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(missing =>
    ensures erasure_missing_legacy_key_rule(candidate, retained, missing),
))]
pub fn missing_legacy_key(candidate: &str, retained: &[String]) -> bool {
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            position <= retained.len(),
            forall |index: int| 0 <= index < position ==> #[trigger] retained@[index]@ != candidate@,
        decreases retained.len() - position,
    ))]
    while position < retained.len() {
        if retained[position].as_str() == candidate {
            return false;
        }
        position += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxDeleteFilter<C> {
    Hold,
    RequireClaim(C),
    RequireUnclaimed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_sandbox_filter_rule(waiting, claim, action),
))]
pub fn sandbox_delete_filter<C>(waiting: bool, claim: Option<C>) -> SandboxDeleteFilter<C> {
    if waiting {
        return SandboxDeleteFilter::Hold;
    }
    match claim {
        Some(claim) => SandboxDeleteFilter::RequireClaim(claim),
        None => SandboxDeleteFilter::RequireUnclaimed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreflightProgress {
    pub waiting: bool,
    pub has_more: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreflightObservation {
    SandboxUnfinished(bool),
    PendingKeys(usize),
    OwnerSettled(bool),
}

#[cfg_attr(verus_keep_ghost, verus_spec(progress =>
    ensures erasure_preflight_progress_rule(prior_waiting, prior_has_more, observations@, progress),
))]
pub fn preflight_progress(
    prior_waiting: bool,
    prior_has_more: bool,
    observations: &[PreflightObservation],
) -> PreflightProgress {
    let mut waiting = prior_waiting;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations.len(),
            waiting == (prior_waiting || exists |i: int| 0 <= i < index
                && is_pending(#[trigger] observations@[i])),
        decreases observations.len() - index,
    ))]
    while index < observations.len() {
        let pending = match observations[index] {
            PreflightObservation::SandboxUnfinished(unfinished) => unfinished,
            PreflightObservation::PendingKeys(count) => count != 0,
            PreflightObservation::OwnerSettled(settled) => !settled,
        };
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(pending == is_pending(observations@[index as int]));
            if pending {
                assert(exists |i: int| 0 <= i < index + 1 && is_pending(#[trigger] observations@[i])) by {
                    assert(is_pending(observations@[index as int]));
                }
            }
        }
        waiting |= pending;
        index += 1;
    }
    PreflightProgress {
        waiting,
        has_more: prior_has_more || waiting,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures erasure_pending_keys_rule(old(retained)@, discovered@, final(retained)@),
))]
pub fn append_pending_keys(retained: &mut Vec<String>, discovered: &[String]) {
    retained.extend_from_slice(discovered);
}
