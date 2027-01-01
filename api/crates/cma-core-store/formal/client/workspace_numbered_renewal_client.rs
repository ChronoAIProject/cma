use cma_core_store::work_claim_authority::rules::{same_value, StoredValue};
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

    pub fn a_bound_operation_has_positive_fences_and_one_admission(row: Ghost<StoredClaim>) {
        let binding = claim_binding();
        let ghost sample = |field: ClaimField| match field {
            ClaimField::Operation | ClaimField::Claim => StoredValue::Object(1),
            ClaimField::Status => StoredValue::Text("preparing"@),
            ClaimField::Kind | ClaimField::ClaimedKind => StoredValue::Text("create_workspace"@),
            ClaimField::Phase | ClaimField::ClaimedPhase => StoredValue::Text("executing"@),
            ClaimField::OperationId | ClaimField::ClaimedOperationId | ClaimField::Owner | ClaimField::ClaimedOwner | ClaimField::RecordHolder => StoredValue::Text("executing"@),
            ClaimField::AdmittedFence | ClaimField::ClaimedAdmittedFence => StoredValue::Integer(3),
            ClaimField::OriginatingFence => StoredValue::Integer(3),
            _ => StoredValue::Integer(5),
        };
        let ghost foreign = |field: ClaimField| match field {
            ClaimField::Owner => StoredValue::Object(1),
            ClaimField::ClaimedOwner => StoredValue::Object(2),
            _ => sample(field),
        };
        proof { reveal_strlit("executing"); }
        assert("executing"@.len() == 9);
        assert(claim_bound(binding, sample) && !claim_bound(binding, foreign) && (claim_bound(binding, row@) ==> (row@(ClaimField::Fence) matches StoredValue::Integer(fence) && fence > 0 && row@(ClaimField::ClaimedFence) == row@(ClaimField::Fence)) && (row@(ClaimField::AdmittedFence) is Missing <==> row@(ClaimField::ClaimedAdmittedFence) is Missing) && !(row@(ClaimField::AdmittedFence) is Null) && !(row@(ClaimField::AdmittedFence) is Undefined) && !(row@(ClaimField::ClaimedAdmittedFence) is Undefined) && !(row@(ClaimField::WorkFence) is Null) && row@(ClaimField::Deadline) is Integer)); // checks claim_binding_rule as numbered-renewal-binding with workspace_numbered_renewal_client::a_bound_operation_has_positive_fences_and_one_admission in workspace_numbered_renewal::binding_matches_exact_numbered_and_ordinary_custody
    }

    pub fn a_lease_that_ends_now_is_not_live(row: Ghost<StoredClaim>) {
        let live = live_claim();
        let ghost same = same_value(row@(ClaimField::WorkFence), row@(ClaimField::RecordFence)) && same_value(row@(ClaimField::Owner), row@(ClaimField::RecordHolder));
        let ghost held = |holder: int| |field: ClaimField| match field {
            ClaimField::WorkFence => StoredValue::Integer(5),
            ClaimField::RecordFence => StoredValue::WholeNumber(5),
            ClaimField::Owner => StoredValue::Object(1),
            ClaimField::RecordHolder => StoredValue::Object(holder),
            _ => StoredValue::Missing,
        };
        assert(!claim_live(live, row@, 7, 7) && claim_live(live, held(1), 8, 7) && !claim_live(live, held(2), 8, 7) && (claim_live(live, row@, 8, 7) <==> same)); // checks live_claim_rule as numbered-renewal-live-plan with workspace_numbered_renewal_client::a_lease_that_ends_now_is_not_live in workspace_numbered_renewal::binding_matches_exact_numbered_and_ordinary_custody
    }

    pub fn a_renewal_neither_shrinks_nor_passes_its_term() {
        let plan = numbered_renewal();
        assert(renewal_result(plan, RenewalTimes { lease_until: 20_000, stored: Some(9_000int), requested: 12_000, now: 5_000, term: 15_000 }) == Some(12_000int) && renewal_result(plan, RenewalTimes { lease_until: 20_000, stored: Some(14_000int), requested: 12_000, now: 5_000, term: 15_000 }) == Some(14_000int) && renewal_result(plan, RenewalTimes { lease_until: 20_000, stored: None, requested: 90_000, now: 5_000, term: 15_000 }) == Some(20_000int) && renewal_result(plan, RenewalTimes { lease_until: 20_001, stored: None, requested: 12_000, now: 5_000, term: 15_000 }) is None && renewal_result(plan, RenewalTimes { lease_until: 20_000, stored: Some(12_000int), requested: 5_000, now: 5_000, term: 15_000 }) is None && renewal_result(plan, RenewalTimes { lease_until: 20_000, stored: None, requested: 5_999, now: 5_000, term: 15_000 }) is None); // checks numbered_renewal_rule as numbered-renewal-plan with workspace_numbered_renewal_client::a_renewal_neither_shrinks_nor_passes_its_term in workspace_numbered_renewal::a_renewal_keeps_its_exact_conditions_and_both_deadlines
    }
}
