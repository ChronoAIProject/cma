use cma_core_store::workspace_numbered_renewal::rules::*;
use vstd::prelude::*;

verus! {
    pub fn current_and_admitted_fences_hold_their_own_coordinates() {
        let fields = claim_fence_fields();
        assert(fields.current@ == "$op_lease.op_fence"@ && fields.claimed_current@ == "$workspace_operation_claim.op_fence"@ && fields.admitted@ == "$op_lease.admitted_fence"@ && fields.claimed_admitted@ == "$workspace_operation_claim.admitted_fence"@ && fields.origin@ == "$workspace_operation_claim.originating_fence"@); // checks numbered_claim_fence_rule as numbered-renewal-fences with workspace_numbered_renewal_client::current_and_admitted_fences_hold_their_own_coordinates in workspace_numbered_renewal::binding_matches_exact_numbered_and_ordinary_custody
    }

    pub fn creation_and_removal_keep_their_original_phase_labels() {
        let labels = claim_labels();
        assert(labels.creating.0@ == "preparing"@ && labels.creating.1@ == "create_workspace"@ && labels.removing.0@ == "removing"@ && labels.removing.1@ == "remove_workspace"@ && labels.phases@[0]@ == "executing"@ && labels.phases@[1]@ == "fencing_rollback"@); // checks numbered_claim_labels_rule as numbered-renewal-labels with workspace_numbered_renewal_client::creation_and_removal_keep_their_original_phase_labels in workspace_numbered_renewal::binding_matches_exact_numbered_and_ordinary_custody
    }

    pub fn live_claim_binds_the_ordinary_lease_to_server_time() {
        let fields = live_claim_fields();
        assert(fields.fences.0@ == "$workspace_operation_claim.work_fence"@ && fields.fences.1@ == "$record.work.lease.fence"@ && fields.holders.0@ == "$op_lease.owner_member"@ && fields.holders.1@ == "$record.work.lease.holder"@ && fields.expiry@ == "$op_lease.lease_until_ms"@ && fields.clock@ == "$$NOW"@); // checks numbered_live_claim_rule as numbered-renewal-live with workspace_numbered_renewal_client::live_claim_binds_the_ordinary_lease_to_server_time in workspace_numbered_renewal::binding_matches_exact_numbered_and_ordinary_custody
    }
}
