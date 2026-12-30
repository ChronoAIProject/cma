use cma_core_store::sandbox_storage::operation_claim::{
    admits_lost_create_issuance, advance_operation_claim, incumbent_renewal_plan,
    operation_claim_admission, operation_claim_read, operation_claim_successor, ClaimEpoch,
    ClaimLeaseRead, ClaimPolicy, ClaimSuccessor, IncumbentRenewal, LostIssuance,
};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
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

    pub fn linked_lost_create_issuance_admission(
        lease: &ActiveOpLease,
        initial_prepared: &ActiveOpLease,
        reclaimed_prepared: &ActiveOpLease,
    )
        requires
            lease_facts(initial_prepared).1 is ClaimPreparedSandbox,
            lease_facts(initial_prepared).2 == 40,
            lease_facts(initial_prepared).3 is None,
            lease_facts(initial_prepared).7 is Executing,
            lease_facts(reclaimed_prepared).1 is ClaimPreparedSandbox,
            lease_facts(reclaimed_prepared).2 == 41,
            lease_facts(reclaimed_prepared).3 == Some(40),
            lease_facts(reclaimed_prepared).7 is Executing,
    {
        let predecessor = admits_lost_create_issuance(lease, LostIssuance::Predecessor);
        let settled = admits_lost_create_issuance(lease, LostIssuance::Settled);
        let initial = admits_lost_create_issuance(initial_prepared, LostIssuance::Predecessor);
        let successor = admits_lost_create_issuance(reclaimed_prepared, LostIssuance::Predecessor);
        let ghost facts = lease_facts(lease);
        let ghost advanced = match facts.3 { None => false, Some(origin) => facts.2 > origin };
        let ghost exact = (!initial && successor)
            && (facts.7 is FencingRollback ==> !predecessor && !settled)
            && (facts.7 is Executing ==> {
                &&& predecessor == (facts.1 is ClaimPreparedSandbox && advanced)
                &&& settled == (facts.1 is ClaimPreparedSandbox || facts.1 is ProvisionSandbox)
            });
        assert(exact); // checks lost_create_issuance_admission_rule with operation_claim_client::linked_lost_create_issuance_admission in operation_claim::lost_create_issuance_checks_kind_phase_and_original_fence
    }

    pub fn linked_operation_claim_advance(
        previous: &ActiveOpLease, plan: ClaimSuccessor<'_>, now: i64,
    ) {
        let ghost old = lease_facts(previous);
        let ghost (expected_owner, eligible_member) = match plan.replacement {
            Some(member) => (member@, member@.len() > 0 && member@ != old.4),
            None => (old.4, old.4.len() > 0 && old.5 <= now),
        };
        let ghost expected_epoch = match &plan.epoch {
            ClaimEpoch::Exact(epoch) => ClaimEpoch::Exact(*epoch),
            ClaimEpoch::AfterReservations(epoch) => ClaimEpoch::AfterReservations(*epoch),
        };
        let result = advance_operation_claim(previous, plan, now);
        let ghost eligible = eligible_member
            && old.2 < i64::MAX as u64 && now as int + 5_000 <= i64::MAX;
        let ghost exact = (result is Some) == eligible && match &result {
            None => true,
            Some(advanced) => {
                let next = lease_facts(&advanced.lease);
                let origin = match old.3 { Some(fence) => fence, None => old.2 };
                &&& next.0 == old.0 && next.1 == old.1 && next.2 as int == old.2 as int + 1
                &&& next.3 == Some(origin) && next.4 == expected_owner
                &&& next.5 as int == now as int + 5_000 && next.6 == old.6 && next.7 == old.7
                &&& advanced.epoch == expected_epoch
            }
        };
        assert(exact); // checks advance_operation_claim_rule with operation_claim_client::linked_operation_claim_advance in operation_claim::claim_advances_the_exact_lease_for_the_selected_owner
    }

    pub fn linked_incumbent_renewal_plan(
        lease: &ActiveOpLease, executing: &ActiveOpLease, rollback: &ActiveOpLease, now: i64,
    )
        requires
            lease_facts(executing).5 == 5_100,
            lease_facts(executing).6 == 5_150,
            lease_facts(executing).7 is Executing,
            lease_facts(rollback).5 == 5_100,
            lease_facts(rollback).6 == 5_150,
            lease_facts(rollback).7 is FencingRollback,
    {
        let result = incumbent_renewal_plan(lease, now);
        let capped = incumbent_renewal_plan(executing, 300);
        let uncapped = incumbent_renewal_plan(rollback, 300);
        let equal = incumbent_renewal_plan(executing, 100);
        let expired = incumbent_renewal_plan(executing, 5_100);
        let ghost prior = lease_facts(lease);
        let ghost proposal = now as int + 5_000;
        let ghost eligible = now < prior.5 && prior.5 as int <= proposal <= i64::MAX as int;
        let ghost exact = (result is Mismatch) == !eligible
            && ((result is AtDeadline) == (eligible && (
                proposal == prior.5 as int || (prior.7 is Executing && prior.6 <= prior.5))))
            && (result matches IncumbentRenewal::Extend(expiry) ==> {
                &&& expiry > prior.5
                &&& if prior.7 is Executing && (prior.6 as int) < proposal {
                    expiry == prior.6
                } else {
                    expiry as int == proposal
                }
            })
            && capped == IncumbentRenewal::Extend(5_150)
            && uncapped == IncumbentRenewal::Extend(5_300)
            && equal is AtDeadline && expired is Mismatch;
        assert(exact); // checks incumbent_renewal_plan_rule with operation_claim_client::linked_incumbent_renewal_plan in operation_claim::incumbent_renewal_checks_live_expiry_and_the_executing_deadline
    }
}
