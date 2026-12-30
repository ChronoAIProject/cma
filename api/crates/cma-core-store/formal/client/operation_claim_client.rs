use cma_core_store::sandbox_storage::operation_claim::{
    admits_lost_create_issuance, advance_operation_claim, claim_commit_action,
    claim_commit_readback, claim_termination_batch, claim_termination_member, claim_write_epoch,
    claim_write_fence_matches, displaced_lease_release_phases, incumbent_renewal_plan,
    incumbent_renewal_readback_matches, operation_claim_admission, operation_claim_read,
    operation_claim_successor, ClaimCommitAction, ClaimEpoch, ClaimLeaseRead, ClaimPolicy,
    ClaimSuccessor, IncumbentRenewal, LostIssuance,
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_operation_runner::receiver::{
    receiver_quiescence_frame, receiver_resource_frame, ReceiverClaim, ReceiverIdentity,
    ReceiverQuiescence, ReceiverResource,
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

    pub fn linked_incumbent_renewal_readback(
        incumbent: ReceiverClaim<'_>, observed: ReceiverClaim<'_>, written_until: i64,
        before: &ActiveOpLease, after: &ActiveOpLease,
    )
        requires
            lease_facts(before).5 == 100,
            lease_facts(after).5 == 150,
            (lease_facts(before).0, lease_facts(before).1, lease_facts(before).2,
                lease_facts(before).3, lease_facts(before).4,
                lease_facts(before).6, lease_facts(before).7)
              == (lease_facts(after).0, lease_facts(after).1, lease_facts(after).2,
                lease_facts(after).3, lease_facts(after).4,
                lease_facts(after).6, lease_facts(after).7),
    {
        let actual = incumbent_renewal_readback_matches(incumbent, observed, written_until);
        let target = ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime-a", boot: "boot-a", home: "home-a",
        });
        let initial = ReceiverClaim {
            sandbox: "sbx-a", resource: ReceiverResource::Sandbox, target,
            lease: before, epoch: 12, generation: 40, attempt: 2,
        };
        let renewed = ReceiverClaim { lease: after, ..initial };
        let ok = incumbent_renewal_readback_matches(initial, renewed, 150);
        let short = incumbent_renewal_readback_matches(initial, renewed, 151);
        let stale = incumbent_renewal_readback_matches(initial,
            ReceiverClaim { epoch: 13, ..renewed }, 150);
        proof {
            reveal_strlit("sbx-a");
            reveal_strlit("runtime-a");
            reveal_strlit("boot-a");
            reveal_strlit("home-a");
        }
        let ghost old = lease_facts(incumbent.lease);
        let ghost new = lease_facts(observed.lease);
        let ghost same = incumbent.sandbox@ == observed.sandbox@
            && incumbent.epoch == observed.epoch
            && incumbent.generation == observed.generation
            && incumbent.attempt == observed.attempt
            && receiver_resource_frame(incumbent.resource) == receiver_resource_frame(observed.resource)
            && receiver_quiescence_frame(incumbent.target) == receiver_quiescence_frame(observed.target)
            && (old.0, old.1, old.2, old.3, old.4, old.6, old.7)
                == (new.0, new.1, new.2, new.3, new.4, new.6, new.7);
        let ghost exact = actual == (same && new.5 >= old.5 && new.5 >= written_until);
        assert(exact && ok && !short && !stale); // checks incumbent_renewal_readback_rule with operation_claim_client::linked_incumbent_renewal_readback in operation_claim::incumbent_renewal_readback_requires_the_written_expiry_and_exact_claim
    }

    pub fn linked_displaced_lease_release(
        resource: ReceiverResource<'_>, lease: &ActiveOpLease,
        executing: &ActiveOpLease, rollback: &ActiveOpLease,
    )
        requires
            lease_facts(executing).4.len() > 0,
            lease_facts(executing).7 is Executing,
            lease_facts(rollback).4.len() > 0,
            lease_facts(rollback).7 is FencingRollback,
    {
        let result = displaced_lease_release_phases(resource, lease);
        let during = displaced_lease_release_phases(ReceiverResource::Sandbox, executing);
        let after = displaced_lease_release_phases(ReceiverResource::Sandbox, rollback);
        let wrong = displaced_lease_release_phases(ReceiverResource::Workspace("ws-a"), executing);
        let ghost current = lease_facts(lease);
        let ghost exact = (result is Some) == (resource is Sandbox && current.4.len() > 0);
        let ghost executing_order = during matches Some(phases)
            && phases@.len() == 2 && phases@[0]@ == "executing"@ && phases@[1]@ == "fencing_rollback"@;
        let ghost rollback_only = after matches Some(phases)
            && phases@.len() == 1 && phases@[0]@ == "fencing_rollback"@;
        assert(exact && executing_order && rollback_only && wrong is None); // checks displaced_lease_release_rule with operation_claim_client::linked_displaced_lease_release in operation_claim::displaced_lease_release_preserves_the_ordered_predecessor_phases
    }

    pub fn linked_claim_termination_member(member: &str) {
        let actual = claim_termination_member(member);
        let present = claim_termination_member("am-a");
        let blank = claim_termination_member(" ");
        let missing = claim_termination_member("");
        proof {
            reveal_strlit("am-a");
            reveal_strlit(" ");
            reveal_strlit("");
        }
        assert(actual == (member@.len() > 0) && present && blank && !missing); // checks claim_termination_member_rule with operation_claim_client::linked_claim_termination_member in operation_claim::termination_lookups_require_real_member_names
    }

    pub fn linked_claim_termination_batch(batch: &[u16]) {
        let actual = claim_termination_batch(batch);
        let ready = claim_termination_batch(&[7u16, 2u16]);
        let empty = claim_termination_batch(&[] as &[u16]);
        assert(actual == (batch@.len() > 0) && ready && !empty); // checks claim_termination_batch_rule with operation_claim_client::linked_claim_termination_batch in operation_claim::termination_lookups_require_real_member_names
    }

    pub fn linked_claim_write_epoch(epoch: u64) {
        let actual = claim_write_epoch(epoch);
        let legacy = claim_write_epoch(0);
        let existing = claim_write_epoch(13);
        let limit = claim_write_epoch(i64::MAX as u64);
        let overflow = claim_write_epoch(i64::MAX as u64 + 1);
        let ghost exact =
            (actual is Err) == (epoch > i64::MAX as u64)
            && (actual == Ok(None)) == (epoch == 0)
            && (actual matches Ok(Some(value)) ==> value as int == epoch as int);
        let ghost examples = legacy == Ok(None) && existing == Ok(Some(13))
            && limit == Ok(Some(i64::MAX)) && overflow is Err;
        assert(exact && examples); // checks claim_write_epoch_rule with operation_claim_client::linked_claim_write_epoch in operation_claim::claim_write_uses_the_planned_epoch_and_exact_acknowledged_fence
    }

    pub fn linked_claim_write_fence(successor: &ActiveOpLease, example: &ActiveOpLease, acknowledged: u64)
        requires lease_facts(example).2 == 41,
    {
        let actual = claim_write_fence_matches(successor, acknowledged);
        let exact = claim_write_fence_matches(example, 41);
        let old = claim_write_fence_matches(example, 40);
        let later = claim_write_fence_matches(example, 42);
        assert(actual == (acknowledged == lease_facts(successor).2) && exact && !old && !later); // checks claim_write_fence_rule with operation_claim_client::linked_claim_write_fence in operation_claim::claim_write_uses_the_planned_epoch_and_exact_acknowledged_fence
    }

    pub fn linked_claim_commit_action(commit: CommitResolution<u32>, successor: u64) {
        let ghost old = commit;
        let action = claim_commit_action(commit, successor);
        let definite = claim_commit_action(CommitResolution::<u32>::Committed, 71u64);
        let uncertain = claim_commit_action(CommitResolution::Unknown(31u32), 73u64);
        let retry = claim_commit_action(CommitResolution::Retry(32u32), 75u64);
        let failure = claim_commit_action(CommitResolution::Failed(33u32), 77u64);
        let ghost ordinary = match &action {
            ClaimCommitAction::Committed(returned) => old is Committed && *returned == successor,
            ClaimCommitAction::ReadBack { successor: value, error } =>
                old == CommitResolution::Unknown(*error) && *value == successor,
            ClaimCommitAction::Retry(error) => old == CommitResolution::Retry(*error),
            ClaimCommitAction::Failed(error) => old == CommitResolution::Failed(*error),
        };
        let ghost examples = definite == ClaimCommitAction::Committed(71u64)
            && uncertain == ClaimCommitAction::ReadBack { successor: 73u64, error: 31u32 }
            && retry == ClaimCommitAction::Retry(32u32) && failure == ClaimCommitAction::Failed(33u32);
        assert(ordinary && examples); // checks claim_commit_action_rule with operation_claim_client::linked_claim_commit_action in operation_claim::claim_commit_retains_the_successor_and_requires_authoritative_readback
    }

    pub fn linked_claim_commit_readback(evidence: Result<u8, u32>, successor: u64) {
        let result = claim_commit_readback(successor, evidence);
        let found = claim_commit_readback(81u64, Ok::<u8, u32>(5));
        let failed = claim_commit_readback(82u64, Err::<u8, u32>(37));
        let ghost exact = match evidence {
            Ok(_) => result == Ok(Confirmed::Replayed(successor)),
            Err(error) => result == Err(error),
        };
        assert(exact && found == Ok(Confirmed::Replayed(81u64)) && failed == Err(37u32)); // checks claim_commit_readback_rule with operation_claim_client::linked_claim_commit_readback in operation_claim::claim_commit_retains_the_successor_and_requires_authoritative_readback
    }
}
