use super::provider_attachment_scan::attachment_boot_id_rule;
use super::attachment_order_policy::order_before;
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn attachment_supplied_fence_rule(supplied: &str, held: &str, supplied_fence: u64, held_fence: u64, result: Option<u64>) -> bool {
    match result { Some(fence) => supplied@ == held@ && supplied_fence != 0 && fence == if supplied_fence > held_fence { supplied_fence } else { held_fence }, None => supplied@ != held@ || supplied_fence == 0 }
}

pub open spec fn attachment_pending_candidate_rule(pending: &str, requested: &str, pending_fence: u64, requested_fence: u64, result: bool) -> bool {
    result <==> pending@ == requested@ && pending_fence <= requested_fence
}

pub open spec fn attachment_receipt_candidate_rule<T>(pending: Option<T>, cached: Option<T>, accepted: Option<(u64,u64)>, result: ReceiptCandidate<T>) -> bool {
    match result {
        ReceiptCandidate::Selected(receipt) => pending == Some(receipt) || (pending is None && cached == Some(receipt)),
        ReceiptCandidate::Unseen => pending is None && cached is None && accepted is None,
        ReceiptCandidate::Superseded => pending is None && cached is None && accepted is Some,
    }
}

pub open spec fn attachment_stream_pin_rule(expected: Option<u128>, observed: u128, allowed: bool) -> bool {
    allowed <==> expected is None || expected == Some(observed)
}

pub open spec fn attachment_identity_rule(identity: AttachmentIdentityRef<'_>, target: (&str,&str,&str), fence: u64, allowed: bool) -> bool {
    allowed <==> identity.runtime@ == target.0@ && identity.slot@ == target.1@ && identity.conversation@ == target.2@
        && identity.authority_fence != 0 && identity.authority_fence <= fence
        && attachment_boot_id_rule(identity.boot.spec_bytes(), true)
        && provider_finality_digest_rule(identity.operation.spec_bytes()) && identity.stream != Some(0u128)
}

pub open spec fn attachment_runtime_epoch_rule(current: Option<u64>, stamp: Option<u64>, matches: bool) -> bool {
    matches <==> current == stamp
}

pub open spec fn attachment_forget_issue_rule(accepted: Option<(u64,u64)>, order: (u64,u64), issued: Option<(bool,u64)>, remove: bool) -> bool {
    remove <==> accepted != Some(order) && issued == Some((false,order.1))
}

pub open spec fn attachment_forget_slot_rule(issued: usize, accepted: Option<(u64,u64)>, forgotten: bool, remove: bool) -> bool {
    remove <==> issued == 0 && accepted is None && !forgotten
}

pub open spec fn attachment_fault_replay_rule(order: (u64,u64), current: Option<(u64,u64)>, cached: bool, pending: Option<(u64,u64)>, refuse: bool) -> bool {
    refuse <==> (current == Some(order) && cached) || pending == Some(order)
}

pub open spec fn attachment_replayed_order_rule(pending: bool, current: Option<(u64,u64)>, order: (u64,u64), latest: (u64,u64), route: ReplayedReceiptOrder) -> bool {
    route == if !pending && current is Some && current != Some(order) {
        if order_before(order,latest) { ReplayedReceiptOrder::IgnoreOlder } else { ReplayedReceiptOrder::Reject }
    } else { ReplayedReceiptOrder::Proceed }
}

pub open spec fn attachment_previous_receipt_rule(boot: &str, operation: &str, expected_boot: &str, expected_operation: &str, matches: bool) -> bool {
    matches <==> boot@ == expected_boot@ && operation@ == expected_operation@
}
pub open spec fn attachment_pending_order_rule(pending: bool, latest: (u64,u64), order: (u64,u64), matches: bool) -> bool {
    matches <==> pending && latest == order
}
pub open spec fn attachment_current_order_rule(current: Option<(u64,u64)>, order: (u64,u64), matches: bool) -> bool {
    matches <==> current == Some(order)
}

pub open spec fn attachment_mutation_targets_rule(route: ProviderMutationRoute<'_>, result: AttachmentTargets) -> bool {
    &&& (result is Single) == (route is OpenComplete || route is PrepareResources || route is Restart || route is PurgeSlot)
    &&& (result is Batch) == (route is RestoreAndReopen)
    &&& (result is None) == !(route is OpenComplete || route is PrepareResources || route is Restart || route is PurgeSlot || route is RestoreAndReopen)
}

}
