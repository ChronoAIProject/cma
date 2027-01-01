use cma_sandbox_adapter::hosted_attachment_discovery_policy::*;
use vstd::prelude::*;

verus! {

pub fn supplied_fence() {
    let higher = attachment_supplied_fence("session","session",7,8);
    let zero = attachment_supplied_fence("session","session",0,8);
    let wrong = attachment_supplied_fence("session","other",7,8);
    assert(higher == Some(8) && zero is None && wrong is None); // checks attachment_supplied_fence_rule with attachment_discovery_policy::supplied_fence in attachment_discovery::exact_attachment_identity_and_receipt_admission
}

pub fn pending_candidate() {
    let current = attachment_pending_candidate_allowed("session","session",7,7);
    let future = attachment_pending_candidate_allowed("session","session",8,7);
    assert(current && !future); // checks attachment_pending_candidate_rule with attachment_discovery_policy::pending_candidate in attachment_discovery::exact_attachment_identity_and_receipt_admission
}

pub fn candidate_precedence() {
    let both = attachment_receipt_candidate(Some(7u64),Some(8u64),Some((1,2)));
    let cached = attachment_receipt_candidate(None,Some(8u64),None);
    let unseen = attachment_receipt_candidate(None::<u64>,None,None);
    let superseded = attachment_receipt_candidate(None::<u64>,None,Some((1,2)));
    assert(both == ReceiptCandidate::Selected(7) && cached == ReceiptCandidate::Selected(8) && unseen is Unseen && superseded is Superseded); // checks attachment_receipt_candidate_rule with attachment_discovery_policy::candidate_precedence in attachment_discovery::exact_attachment_identity_and_receipt_admission
}

pub fn pinned_stream() {
    let exact = attachment_stream_pin_allowed(Some(7),7);
    let different = attachment_stream_pin_allowed(Some(8),7);
    let unpinned = attachment_stream_pin_allowed(None,7);
    assert(exact && !different && unpinned); // checks attachment_stream_pin_rule with attachment_discovery_policy::pinned_stream in attachment_discovery::exact_attachment_identity_and_receipt_admission
}

pub fn identity_fields(identity: AttachmentIdentityRef<'_>, target: (&str,&str,&str), fence: u64) {
    use cma_sandbox_adapter::hosted_provider_attachment_scan::attachment_boot_id_rule;
    use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
    use vstd::string::StringSliceAdditionalSpecFns;
    let ghost original = identity;
    let allowed = attachment_identity_allowed(identity,target,fence);
    assert(allowed <==> original.runtime@ == target.0@ && original.slot@ == target.1@ && original.conversation@ == target.2@ // checks attachment_identity_rule with attachment_discovery_policy::identity_fields in attachment_discovery::exact_attachment_identity_and_receipt_admission
        && original.authority_fence != 0 && original.authority_fence <= fence && original.stream != Some(0u128)
        && attachment_boot_id_rule(original.boot.spec_bytes(),true) && provider_finality_digest_rule(original.operation.spec_bytes()));
}

pub fn runtime_epoch() {
    let exact = attachment_runtime_epoch_matches(Some(7),Some(7));
    let changed = attachment_runtime_epoch_matches(Some(8),Some(7));
    assert(exact && !changed); // checks attachment_runtime_epoch_rule with attachment_discovery_policy::runtime_epoch in attachment_discovery::forget_and_fault_replay_keep_retained_authority
}

pub fn forget_issue() {
    let original = attachment_forget_issue(None,(1,2),Some((false,2)));
    let retried = attachment_forget_issue(None,(1,2),Some((true,2)));
    let accepted = attachment_forget_issue(Some((1,2)),(1,2),Some((false,2)));
    assert(original && !retried && !accepted); // checks attachment_forget_issue_rule with attachment_discovery_policy::forget_issue in attachment_discovery::forget_and_fault_replay_keep_retained_authority
}

pub fn forget_slot() {
    let empty = attachment_forget_slot(0,None,false);
    let forgotten = attachment_forget_slot(0,None,true);
    let issued = attachment_forget_slot(1,None,false);
    assert(empty && !forgotten && !issued); // checks attachment_forget_slot_rule with attachment_discovery_policy::forget_slot in attachment_discovery::forget_and_fault_replay_keep_retained_authority
}

pub fn fault_replay() {
    let cached = attachment_fault_replay_refused((1,2),Some((1,2)),true,None);
    let pending = attachment_fault_replay_refused((1,2),None,false,Some((1,2)));
    let unrelated = attachment_fault_replay_refused((1,2),Some((1,3)),true,None);
    assert(cached && pending && !unrelated); // checks attachment_fault_replay_rule with attachment_discovery_policy::fault_replay in attachment_discovery::forget_and_fault_replay_keep_retained_authority
}

pub fn replay_order() {
    let older = attachment_replayed_order(false,Some((1,3)),(1,2),(1,3));
    let changed = attachment_replayed_order(false,Some((1,3)),(1,4),(1,3));
    let pending = attachment_replayed_order(true,Some((1,3)),(1,4),(1,3));
    assert(older == ReplayedReceiptOrder::IgnoreOlder && changed == ReplayedReceiptOrder::Reject && pending == ReplayedReceiptOrder::Proceed); // checks attachment_replayed_order_rule with attachment_discovery_policy::replay_order in attachment_discovery::forget_and_fault_replay_keep_retained_authority
}

pub fn previous_identity() {
    let exact = attachment_previous_receipt_matches("boot","operation","boot","operation");
    let changed = attachment_previous_receipt_matches("boot","other","boot","operation");
    assert(exact && !changed); // checks attachment_previous_receipt_rule with attachment_discovery_policy::previous_identity in attachment_discovery::exact_attachment_identity_and_receipt_admission
}

pub fn pending_order() {
    let exact = attachment_pending_order_matches(true,(1,2),(1,2));
    let missing = attachment_pending_order_matches(false,(1,2),(1,2));
    assert(exact && !missing); // checks attachment_pending_order_rule with attachment_discovery_policy::pending_order in attachment_discovery::forget_and_fault_replay_keep_retained_authority
}

pub fn current_order() {
    let exact = attachment_current_order_matches(Some((1,2)),(1,2));
    let absent = attachment_current_order_matches(None,(1,2));
    assert(exact && !absent); // checks attachment_current_order_rule with attachment_discovery_policy::current_order in attachment_discovery::forget_and_fault_replay_keep_retained_authority
}

pub fn mutation_targets() {
    use cma_sandbox_adapter::hosted_provider_endpoint_policy::ProviderMutationRoute::*;
    let open = attachment_mutation_targets(OpenComplete);
    let prepare = attachment_mutation_targets(PrepareResources);
    let restart = attachment_mutation_targets(Restart);
    let purge = attachment_mutation_targets(PurgeSlot("agent"));
    let restore = attachment_mutation_targets(RestoreAndReopen);
    let stop = attachment_mutation_targets(Stop);
    assert(open is Single && prepare is Single && restart is Single && purge is Single && restore is Batch && stop is None); // checks attachment_mutation_targets_rule with attachment_discovery_policy::mutation_targets in attachment_discovery::attachment_targets_preserve_all_mutation_tags
    let bootstrap = attachment_mutation_targets(Bootstrap);
    let prepared = attachment_mutation_targets(BootstrapPrepared);
    let initialize = attachment_mutation_targets(InitializeWorkspace);
    let remove = attachment_mutation_targets(RemoveWorkspace);
    let install = attachment_mutation_targets(InstallSkill);
    let rotate = attachment_mutation_targets(RotateCredential);
    assert(bootstrap is None && prepared is None && initialize is None && remove is None && install is None && rotate is None);
}

}
