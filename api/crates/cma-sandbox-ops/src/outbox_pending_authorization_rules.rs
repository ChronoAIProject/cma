//! Authorize the original pending compensation debt and any rollback evidence.

use crate::outbox_payable_mint_rules::ReferenceResource;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_pending_authorization_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CREATE_KINDS: [&str; 2] = ["provision_sandbox", "claim_prepared_sandbox"];
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETIRE_KIND: [&str; 1] = ["retire_sandbox"];

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum PendingDebtIntent {
    Credential,
    Channel,
    Home,
    HomeReservation,
    HomeGroup,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum PendingExtra<'a> {
    None,
    DispatchedHome(&'a str),
    ReviveRollback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PendingLease<'a> {
    pub statuses: &'static [&'static str],
    pub operations: &'static [&'static str],
    pub phase: &'static str,
    pub extra: PendingExtra<'a>,
}

// Rule — Read the optional status only for the original conditional Sandbox routes.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures pending_status_read_rule(resource, intent, read)))]
pub fn pending_status_read(resource: ReferenceResource<'_>, intent: PendingDebtIntent) -> bool {
    matches!(resource, ReferenceResource::Sandbox(_))
        && !matches!(intent, PendingDebtIntent::Channel)
}

// Rule — A pending debt uses the original exact lease for its resource, intent and stored status.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures pending_lease_rule(resource, intent, status, plan)))]
pub fn pending_lease<'a>(
    resource: ReferenceResource<'a>,
    intent: PendingDebtIntent,
    status: Option<&str>,
) -> Option<PendingLease<'a>> {
    let plan = match (resource, intent) {
        (ReferenceResource::Sandbox(sandbox), PendingDebtIntent::HomeGroup)
            if status == Some("failed") =>
        {
            PendingLease {
                statuses: &["failed"],
                operations: &["provision_sandbox"],
                phase: "fencing_rollback",
                extra: PendingExtra::DispatchedHome(sandbox),
            }
        }
        (ReferenceResource::Sandbox(_), intent)
            if status == Some("failed")
                && matches!(
                    intent,
                    PendingDebtIntent::Home | PendingDebtIntent::HomeReservation
                ) =>
        {
            PendingLease {
                statuses: &["failed"],
                operations: &CREATE_KINDS,
                phase: "fencing_rollback",
                extra: PendingExtra::None,
            }
        }
        (ReferenceResource::Sandbox(_), PendingDebtIntent::Credential)
            if status == Some("paused") =>
        {
            PendingLease {
                statuses: &["paused"],
                operations: &["revive_sandbox"],
                phase: "fencing_rollback",
                extra: PendingExtra::ReviveRollback,
            }
        }
        (ReferenceResource::Sandbox(_), _) => PendingLease {
            statuses: &["retiring"],
            operations: &RETIRE_KIND,
            phase: "executing",
            extra: PendingExtra::None,
        },
        (ReferenceResource::Workspace(_), PendingDebtIntent::Channel) => PendingLease {
            statuses: &["removing", "removed"],
            operations: &["remove_workspace"],
            phase: "executing",
            extra: PendingExtra::None,
        },
        (ReferenceResource::Agent(_), PendingDebtIntent::Channel) => PendingLease {
            statuses: &["deleting", "deleted"],
            operations: &["delete_agent"],
            phase: "executing",
            extra: PendingExtra::None,
        },
        _ => return None,
    };
    Some(plan)
}

// Rule — Failed Create Home debt requires exactly one target and that target must be the recorded dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures pending_sole_dispatch_rule(targets, selected)))]
pub fn pending_sole_dispatch<'a, T>(targets: &[Option<&'a T>]) -> Option<&'a T> {
    if targets.len() == 1 {
        targets[0]
    } else {
        None
    }
}

// Rule — Only a deadline or a refused effect qualifies the paused Revive rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures pending_revive_cause_rule(cause, allowed)))]
pub fn pending_revive_cause(cause: Option<&str>) -> bool {
    cause == Some("deadline") || cause == Some("effect_refused")
}

// Rule — A paused Revive rollback must retain nonblank original evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures pending_revive_digest_rule(digest, allowed)))]
pub fn pending_revive_digest(digest: Option<&str>) -> bool {
    match digest {
        Some(digest) => cma_types::nonblank(digest),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PendingHomeOrigin<'a> {
    pub sandbox: &'a str,
    pub operation: &'a str,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PendingHomeRelease<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PendingDispatchMarker<'a> {
    pub field_count: usize,
    pub operation: &'a str,
    pub fence: i64,
    pub allocation: &'a str,
    pub generation: i64,
    pub digest: &'a str,
    pub single_post: bool,
}

// Rule — Failed Create Home debt needs the original Sandbox, exact release and both complete dispatch markers.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures pending_failed_home_rule(sandbox, original, release, expected, observed, allowed)))]
pub fn pending_failed_home(
    sandbox: &str,
    original: PendingHomeOrigin<'_>,
    release: PendingHomeRelease<'_>,
    expected: Option<PendingDispatchMarker<'_>>,
    observed: [Option<PendingDispatchMarker<'_>>; 2],
) -> bool {
    let fence = if original.fence <= i64::MAX as u64 {
        Some(original.fence as i64)
    } else {
        None
    };
    if original.sandbox != sandbox
        || release.operation != Some(original.operation)
        || release.fence != fence
    {
        return false;
    }
    let Some(original_marker) = expected else {
        return false;
    };
    if original_marker.field_count != 6 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= 2,
        original.sandbox@ == sandbox@,
        pending_text_is(release.operation, original.operation),
        release.fence == (if original.fence <= i64::MAX as u64 { Some(original.fence as i64) } else { None }),
        expected == Some(original_marker),
        original_marker.field_count == 6,
        forall|i: int| 0 <= i < index ==> pending_dispatch_marker_matches(original_marker, #[trigger] observed@[i]),
        decreases 2 - index,
    ))]
    while index < 2 {
        let Some(marker) = observed[index] else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(observed@[index as int] is None);
            }
            return false;
        };
        if marker.field_count != original_marker.field_count
            || marker.operation != original_marker.operation
            || marker.fence != original_marker.fence
            || marker.allocation != original_marker.allocation
            || marker.generation != original_marker.generation
            || marker.digest != original_marker.digest
            || marker.single_post != original_marker.single_post
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!pending_dispatch_marker_matches(original_marker, observed@[index as int]));
                if index == 0 {
                    assert(!pending_dispatch_marker_matches(original_marker, observed@[0]));
                } else {
                    assert(index == 1);
                    assert(!pending_dispatch_marker_matches(original_marker, observed@[1]));
                }
                assert(!exact_pending_failed_home(sandbox, original, release, expected, observed));
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if index == 2 {
            assert(pending_dispatch_marker_matches(original_marker, observed@[0]));
            assert(pending_dispatch_marker_matches(original_marker, observed@[1]));
        }
    }
    true
}
