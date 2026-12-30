use cma_core_store::sandbox_storage::operation_claim::{
    operation_claim_admission, operation_claim_read, operation_claim_successor, ClaimEpoch,
    ClaimLeaseRead, ClaimPolicy,
};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn linked_claim_admission(epoch: u64) {
        let expired = operation_claim_admission(ClaimPolicy::Expired, "same", 4, "same", epoch);
        let terminated = operation_claim_admission(ClaimPolicy::TerminatedOwner, "same", 4, "same", 5);
        let stale = operation_claim_admission(ClaimPolicy::TerminatedOwner, "same", 4, "other", 4);
        let unclaimed = operation_claim_admission(ClaimPolicy::Unclaimed, "unclaimed", 4, "other", 5);
        let foreign_route = operation_claim_admission(ClaimPolicy::Unclaimed, "same", 4, "other", 3);
        proof {
            reveal_strlit("same");
            reveal_strlit("other");
            reveal_strlit("unclaimed");
        }
        let ghost exact = ((expired is Proceed) == (epoch == 4))
            && ((expired is InvalidCustody) == (epoch != 4))
            && terminated is Superseded && stale is InvalidCustody
            && unclaimed is Proceed && foreign_route is Superseded;
        assert(exact); // checks operation_claim_admission_rule with operation_claim_client::linked_claim_admission in operation_claim::claim_admission_refusal_precedes_epoch_validation
    }

    pub fn linked_claim_read(member: &str, observed: i64, now: i64) {
        let expired = operation_claim_read(ClaimPolicy::Expired, member, OpExecPhase::Executing, observed, now);
        let terminated = operation_claim_read(ClaimPolicy::TerminatedOwner, member, OpExecPhase::FencingRollback, 40, 80);
        let unclaimed = operation_claim_read(ClaimPolicy::Unclaimed, "unclaimed", OpExecPhase::Executing, 90, 80);
        let ghost exact = expired.terminated_member is None && expired.phase is Executing
            && !expired.require_live_lease && expired.retry_due_at == now
            && expired.lease == ClaimLeaseRead::Expired { observed, at_most: now }
            && terminated.terminated_member == Some(member) && terminated.phase is FencingRollback
            && !terminated.require_live_lease && terminated.retry_due_at == 80
            && terminated.lease == ClaimLeaseRead::Exact(40)
            && unclaimed.terminated_member is None && unclaimed.lease == ClaimLeaseRead::Exact(90);
        assert(exact); // checks operation_claim_read_rule with operation_claim_client::linked_claim_read in operation_claim::claim_reads_exact_expiry_and_checks_only_terminated_member
    }

    pub fn linked_claim_successor(member: &str, epoch: u64) {
        let missing = operation_claim_successor("old", 0, member, epoch);
        let incumbent = operation_claim_successor("old", 4, "old", 4);
        let replacement = operation_claim_successor("old", 4, "new", 5);
        proof { reveal_strlit("old"); reveal_strlit("new"); }
        let ghost exact = missing.epoch == ClaimEpoch::Exact(0)
            && (member@ == "old"@ ==> missing.replacement is None)
            && (member@ != "old"@ ==> missing.replacement == Some(member))
            && incumbent.replacement is None && incumbent.epoch == ClaimEpoch::Exact(4)
            && replacement.replacement == Some("new")
            && replacement.epoch == ClaimEpoch::AfterReservations(5);
        assert(exact); // checks operation_claim_successor_rule with operation_claim_client::linked_claim_successor in operation_claim::claim_successor_keeps_missing_epoch_and_floors_only_replacement
    }
}
