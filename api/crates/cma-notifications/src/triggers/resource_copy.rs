//! Select automatic copy from the original recipient and resource snapshot.

use super::{AutomaticKind, RetainedRuntime};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("resource_copy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomaticCopySource {
    Agent,
    Usage,
    Sandbox,
}

// Rule — Approval notices read an Agent. Credit notices link to Usage without any resource read.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures automatic_copy_source_rule(kind, source)))]
pub fn automatic_copy_source(kind: &str) -> AutomaticCopySource {
    if kind == "agent_approval_needed" {
        AutomaticCopySource::Agent
    } else if kind == "credit_used_up" {
        AutomaticCopySource::Usage
    } else {
        AutomaticCopySource::Sandbox
    }
}

// Rule — Only a current, undeleted Agent owned by the inbox recipient may reveal an approval.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures approval_copy_owner_rule(subject, observed, allowed)))]
pub fn approval_copy_owned(subject: &str, observed: Option<(&str, bool)>) -> bool {
    match observed {
        Some((owner, deleted)) => owner == subject && !deleted,
        None => false,
    }
}

// Rule — Match the typed cause against every pending request before revealing any Agent copy.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures approval_copy_matches_rule(cause, pending@, matched)))]
pub fn approval_copy_matches(cause: Option<&str>, pending: &[Option<&str>]) -> bool {
    let Some(request) = cause else {
        return false;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= pending@.len(),
        cause == Some(request),
        forall |i: int| 0 <= i < index ==> !approval_copy_same_request(request, #[trigger] pending@[i]),
        decreases pending@.len() - index,
    ))]
    while index < pending.len() {
        if let Some(id) = pending[index] {
            if id == request {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(approval_copy_same_request(request, pending@[index as int]));
                    assert(exists |i: int| 0 <= i < pending@.len() &&
                        approval_copy_same_request(request, #[trigger] pending@[i]));
                    assert(approval_copy_matches_rule(cause, pending@, true));
                }
                return true;
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!approval_copy_same_request(request, pending@[index as int]));
        }
        index += 1;
    }
    false
}

// Rule — Select only the exact recipient's eligible Sandbox notice and carry its retained runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures sandbox_copy_snapshot_rule(kind, recipient, resource, observed, plan)))]
pub fn sandbox_copy_snapshot<'a>(
    kind: &str,
    recipient: &str,
    resource: &'a str,
    observed: Option<(&str, &str, Option<&'a str>)>,
) -> Option<(AutomaticKind, RetainedRuntime<'a>, &'a str)> {
    let (owner, status, version) = observed?;
    if owner != recipient {
        return None;
    }
    let paused = status == "paused";
    let live = paused || status == "active";
    let kind = if kind == "sandbox_paused" && paused {
        AutomaticKind::SandboxPaused
    } else if kind == "sandbox_runtime_update_finished" && live {
        AutomaticKind::RuntimeUpdateFinished
    } else if kind == "sandbox_runtime_update_failed" && live {
        AutomaticKind::RuntimeUpdateFailed
    } else {
        return None;
    };
    let runtime = match version {
        Some(version) if paused => RetainedRuntime::Paused { version },
        Some(version) => RetainedRuntime::Running { version },
        None => RetainedRuntime::Unavailable,
    };
    Some((kind, runtime, resource))
}
