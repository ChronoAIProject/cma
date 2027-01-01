//! Preserve the original attachment candidate, receipt and output-stream admission.
use super::attachment_order_policy::attachment_order_before;
use super::provider_endpoint_policy::ProviderMutationRoute;
use super::provider_attachment_scan::attachment_boot_id_allowed;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_discovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_supplied_fence_rule(supplied_conversation, held_conversation, supplied_fence, held_fence, result)))]
pub fn attachment_supplied_fence(
    supplied_conversation: &str,
    held_conversation: &str,
    supplied_fence: u64,
    held_fence: u64,
) -> Option<u64> {
    if supplied_conversation == held_conversation && supplied_fence != 0 {
        Some(supplied_fence.max(held_fence))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_pending_candidate_rule(pending_conversation, requested_conversation, pending_fence, requested_fence, result)))]
pub fn attachment_pending_candidate_allowed(
    pending_conversation: &str,
    requested_conversation: &str,
    pending_fence: u64,
    requested_fence: u64,
) -> bool {
    pending_conversation == requested_conversation && pending_fence <= requested_fence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptCandidate<Receipt> {
    Selected(Receipt),
    Unseen,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_receipt_candidate_rule(pending, cached, accepted, result)))]
pub fn attachment_receipt_candidate<T>(
    pending: Option<T>,
    cached: Option<T>,
    accepted: Option<(u64, u64)>,
) -> ReceiptCandidate<T> {
    match pending {
        Some(pending) => ReceiptCandidate::Selected(pending),
        None => match cached {
            Some(cached) => ReceiptCandidate::Selected(cached),
            None if accepted.is_none() => ReceiptCandidate::Unseen,
            None => ReceiptCandidate::Superseded,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attachment_stream_pin_rule(expected, observed, allowed)))]
pub fn attachment_stream_pin_allowed(expected: Option<u128>, observed: u128) -> bool {
    match expected {
        Some(expected) => expected == observed,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AttachmentIdentityRef<'a> {
    pub runtime: &'a str,
    pub slot: &'a str,
    pub conversation: &'a str,
    pub authority_fence: u64,
    pub boot: &'a str,
    pub operation: &'a str,
    pub stream: Option<u128>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attachment_identity_rule(identity, target, fence, allowed)))]
pub fn attachment_identity_allowed(
    identity: AttachmentIdentityRef<'_>,
    target: (&str, &str, &str),
    fence: u64,
) -> bool {
    identity.runtime == target.0
        && identity.slot == target.1
        && identity.conversation == target.2
        && identity.authority_fence != 0
        && identity.authority_fence <= fence
        && attachment_boot_id_allowed(identity.boot.as_bytes())
        && cma_runtime_wire::provider_finality::digest(identity.operation)
        && !matches!(identity.stream, Some(0))
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures attachment_runtime_epoch_rule(current, stamp, matches)))]
pub fn attachment_runtime_epoch_matches(current: Option<u64>, stamp: Option<u64>) -> bool {
    current == stamp
}

#[cfg_attr(verus_keep_ghost, verus_spec(remove => ensures attachment_forget_issue_rule(accepted, order, issued, remove)))]
pub fn attachment_forget_issue(
    accepted: Option<(u64, u64)>,
    order: (u64, u64),
    issued: Option<(bool, u64)>,
) -> bool {
    accepted != Some(order) && matches!(issued, Some((false, sequence)) if sequence == order.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(remove => ensures attachment_forget_slot_rule(issued, accepted, forgotten, remove)))]
pub fn attachment_forget_slot(
    issued: usize,
    accepted: Option<(u64, u64)>,
    forgotten: bool,
) -> bool {
    issued == 0 && accepted.is_none() && !forgotten
}

#[cfg_attr(verus_keep_ghost, verus_spec(refuse => ensures attachment_fault_replay_rule(order, current, cached, pending, refuse)))]
pub fn attachment_fault_replay_refused(
    order: (u64, u64),
    current: Option<(u64, u64)>,
    cached: bool,
    pending: Option<(u64, u64)>,
) -> bool {
    (current == Some(order) && cached) || pending == Some(order)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReplayedReceiptOrder {
    Proceed,
    IgnoreOlder,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures attachment_replayed_order_rule(pending, current, order, latest, route)))]
pub fn attachment_replayed_order(
    pending: bool,
    current: Option<(u64, u64)>,
    order: (u64, u64),
    latest: (u64, u64),
) -> ReplayedReceiptOrder {
    if !pending && current.is_some() && current != Some(order) {
        if attachment_order_before(order, latest) {
            ReplayedReceiptOrder::IgnoreOlder
        } else {
            ReplayedReceiptOrder::Reject
        }
    } else {
        ReplayedReceiptOrder::Proceed
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures attachment_previous_receipt_rule(boot, operation, expected_boot, expected_operation, matches)))]
pub fn attachment_previous_receipt_matches(
    boot: &str,
    operation: &str,
    expected_boot: &str,
    expected_operation: &str,
) -> bool {
    boot == expected_boot && operation == expected_operation
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures attachment_pending_order_rule(pending, latest, order, matches)))]
pub fn attachment_pending_order_matches(
    pending: bool,
    latest: (u64, u64),
    order: (u64, u64),
) -> bool {
    pending && latest == order
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures attachment_current_order_rule(current, order, matches)))]
pub fn attachment_current_order_matches(current: Option<(u64, u64)>, order: (u64, u64)) -> bool {
    current == Some(order)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttachmentTargets {
    None,
    Single,
    Batch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_mutation_targets_rule(route, result)))]
pub fn attachment_mutation_targets(route: ProviderMutationRoute<'_>) -> AttachmentTargets {
    use ProviderMutationRoute::*;
    match route {
        OpenComplete | PrepareResources | Restart | PurgeSlot(_) => AttachmentTargets::Single,
        RestoreAndReopen => AttachmentTargets::Batch,
        _ => AttachmentTargets::None,
    }
}
