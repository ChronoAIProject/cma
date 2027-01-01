use cma_core_store::sandbox_transactions::operation_claim_rules::{
    claim_custody_admitted, claim_cutoff, claim_policy_admits, claim_termination, claimed_epoch,
    claim_death_witnessed, claim_next, claimed_fence, confirmed_renewal, lease_claim, lease_release_admitted, lost_issuance_admitted,
    named_member, one_result_of, released_phases, renewal_retry_phase, renewed_until, ClaimPolicy, LeaseClaim, LostIssuance, OtherFence,
};
use cma_core_store::sandbox_transactions::phase_write_rules::{PhaseNext, PhaseResult};
use cma_kit_mongo::guarded::PreemptionOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, OperationResource};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn a_policy_names_its_claimant(holder: &str, member: &str)
        requires member@ != holder@,
    {
        let expired = claim_policy_admits(ClaimPolicy::Expired, holder, holder);
        let dead = claim_policy_admits(ClaimPolicy::TerminatedOwner, holder, member);
        let own_death = claim_policy_admits(ClaimPolicy::TerminatedOwner, holder, holder);
        let free = claim_policy_admits(ClaimPolicy::Unclaimed, "unclaimed", holder);
        let held = claim_policy_admits(ClaimPolicy::Unclaimed, holder, member);
        let ghost exact = expired && dead && !own_death && free == (holder@ != "unclaimed"@)
            && (holder@ != "unclaimed"@ ==> !held);
        assert(exact); // checks claim_policy_rule with operation_claim_client::a_policy_names_its_claimant in sandbox_operation_claims::a_claim_without_custody_is_refused
    }

    pub fn a_new_member_needs_a_higher_epoch(holder: &str, member: &str)
        requires member@ != holder@, member@.len() > 0, holder@.len() > 0,
    {
        let own = claim_custody_admitted(holder, holder, 5, 5);
        let own_higher = claim_custody_admitted(holder, holder, 5, 6);
        let new_equal = claim_custody_admitted(holder, member, 5, 5);
        let new_higher = claim_custody_admitted(holder, member, 5, 6);
        proof { reveal_strlit(""); }
        let unnamed = claim_custody_admitted(holder, "", 5, 6);
        assert(own && !own_higher && !new_equal && new_higher && !unnamed); // checks claim_custody_rule with operation_claim_client::a_new_member_needs_a_higher_epoch in sandbox_operation_claims::a_claim_without_custody_is_refused
    }

    pub fn only_an_expired_claim_waits(now_ms: i64) {
        let expired = claim_cutoff(ClaimPolicy::Expired, now_ms);
        let dead = claim_cutoff(ClaimPolicy::TerminatedOwner, now_ms);
        let free = claim_cutoff(ClaimPolicy::Unclaimed, now_ms);
        assert(expired == Some(now_ms) && dead is None && free is None); // checks claim_cutoff_rule with operation_claim_client::only_an_expired_claim_waits in sandbox_operation_claims::a_claim_names_the_exact_held_lease
    }

    pub fn only_a_death_claim_reads_the_holder(holder: &str) {
        let expired = claim_termination(ClaimPolicy::Expired, holder);
        let dead = claim_termination(ClaimPolicy::TerminatedOwner, holder);
        let free = claim_termination(ClaimPolicy::Unclaimed, holder);
        assert(expired is None && free is None && dead is Some && dead->0@ == holder@); // checks claim_termination_rule with operation_claim_client::only_a_death_claim_reads_the_holder in sandbox_operation_claims::only_a_death_claim_reads_the_member
    }

    pub fn only_a_read_death_lets_the_claim_go_on(row: u64) {
        let dead = claim_death_witnessed(ClaimPolicy::TerminatedOwner, Some(row));
        let alive = claim_death_witnessed(ClaimPolicy::TerminatedOwner, None::<u64>);
        let expired = claim_death_witnessed(ClaimPolicy::Expired, None::<u64>);
        let free = claim_death_witnessed(ClaimPolicy::Unclaimed, None::<u64>);
        assert(dead && !alive && expired && free); // checks claim_death_rule with operation_claim_client::only_a_read_death_lets_the_claim_go_on in sandbox_operation_claims::only_a_death_claim_reads_the_member
    }

    pub fn a_claim_that_never_started_is_not_repeated() {
        let start = claim_next(PhaseResult::StartFailed { transient: true });
        let write = claim_next(PhaseResult::WriteFailed { transient: true });
        let commit = claim_next(PhaseResult::CommitAborted);
        let unknown = claim_next(PhaseResult::CommitUnknown);
        assert(start is Refuse && write is Retry && commit is Retry && unknown is ReadBack); // checks claim_next_rule with operation_claim_client::a_claim_that_never_started_is_not_repeated in sandbox_operation_claims::a_claim_that_never_started_is_not_repeated
    }

    pub fn an_unnamed_member_has_no_row(member: &str)
        requires member@.len() > 0,
    {
        proof { reveal_strlit(""); }
        let named = named_member(member);
        let unnamed = named_member("");
        assert(named is Some && named->0@ == member@ && unnamed is None); // checks named_member_rule with operation_claim_client::an_unnamed_member_has_no_row in sandbox_operation_claims::an_unnamed_member_reads_no_row
    }

    pub fn the_holder_reacquires(holder: &str, member: &str)
        requires member@ != holder@,
    {
        let own = lease_claim(holder, holder);
        let other = lease_claim(holder, member);
        assert(own is Reacquire && other is TakeOver); // checks lease_claim_rule with operation_claim_client::the_holder_reacquires in sandbox_operation_claims::a_claim_advances_the_fence_and_its_epoch
    }

    pub fn a_new_member_passes_the_reservations<E, F: FnOnce(u64) -> Result<u64, E>>(
        holder: &str, member: &str, after_reservations: F, Ghost(next): Ghost<Result<u64, E>>,
    )
        requires
            member@ != holder@,
            after_reservations.requires((6,)), one_result_of(after_reservations, 6), after_reservations.ensures((6,), next),
    {
        let never = |epoch: u64| -> (next: Result<u64, E>) requires false, { Ok(0) };
        let unowned = claimed_epoch(0, holder, member, 6, never);
        let own = claimed_epoch(5, holder, holder, 5, never);
        let taken = claimed_epoch(5, holder, member, 6, after_reservations);
        assert(unowned == Ok::<u64, E>(0) && own == Ok::<u64, E>(5) && taken == next); // checks claimed_epoch_rule with operation_claim_client::a_new_member_passes_the_reservations in sandbox_operation_claims::a_claim_advances_the_fence_and_its_epoch
    }

    pub fn a_claim_writes_exactly_its_fence(successor: u64) {
        let own = claimed_fence(PreemptionOutcome::Applied { fence: 7 }, 7, successor);
        let other = claimed_fence(PreemptionOutcome::Applied { fence: 8 }, 7, successor);
        let stale = claimed_fence(PreemptionOutcome::StaleFence, 7, successor);
        let superseded = claimed_fence(PreemptionOutcome::Superseded, 7, successor);
        let ghost exact = own == Ok::<Confirmed<u64>, OtherFence>(Confirmed::Applied(successor)) && other is Err
            && stale == Ok::<Confirmed<u64>, OtherFence>(Confirmed::StaleFence)
            && superseded == Ok::<Confirmed<u64>, OtherFence>(Confirmed::Superseded);
        assert(exact); // checks claimed_fence_rule with operation_claim_client::a_claim_writes_exactly_its_fence in sandbox_operation_claims::a_claim_is_confirmed_only_with_its_own_fence
    }

    pub fn an_executing_lease_ends_at_its_deadline() {
        let bounded = renewed_until(OpExecPhase::Executing, 90, 40, 60);
        let shorter = renewed_until(OpExecPhase::Executing, 50, 40, 60);
        let spent = renewed_until(OpExecPhase::Executing, 90, 60, 60);
        let rollback = renewed_until(OpExecPhase::FencingRollback, 90, 60, 60);
        assert(bounded == Some(60i64) && shorter == Some(50i64) && spent is None && rollback == Some(90i64)); // checks renewed_until_rule with operation_claim_client::an_executing_lease_ends_at_its_deadline in sandbox_operation_claims::an_executing_lease_ends_at_its_deadline
    }

    pub fn a_renewal_is_the_same_longer_lease(stored: OperationContext, foreign: OperationContext, expected: &OperationContext)
        requires foreign.attempt != expected.attempt,
    {
        let ghost row = stored;
        let renews = stored.renews_receiver_operation(expected);
        let confirmed = confirmed_renewal(Some(stored), expected);
        let refused = confirmed_renewal(Some(foreign), expected);
        let missing = confirmed_renewal(None, expected);
        assert(confirmed == (if renews { Some(row) } else { None }) && refused is None && missing is None); // checks confirmed_renewal_rule with operation_claim_client::a_renewal_is_the_same_longer_lease in sandbox_operation_claims::a_renewal_is_the_same_longer_lease
    }

    pub fn a_refused_renewal_tries_the_rollback() {
        let superseded = renewal_retry_phase(&Confirmed::Superseded, OpExecPhase::Executing);
        let rollback = renewal_retry_phase(&Confirmed::Superseded, OpExecPhase::FencingRollback);
        let stale = renewal_retry_phase(&Confirmed::StaleFence, OpExecPhase::Executing);
        let applied = renewal_retry_phase(&Confirmed::Applied(()), OpExecPhase::Executing);
        assert(superseded == Some(OpExecPhase::FencingRollback) && rollback is None && stale is None && applied is None); // checks renewal_retry_rule with operation_claim_client::a_refused_renewal_tries_the_rollback in sandbox_operation_claims::a_refused_renewal_also_tries_the_rollback
    }

    pub fn only_a_held_sandbox_lease_is_released(holder: &str, sandbox: &OperationResource, workspace: &OperationResource, agent: &OperationResource)
        requires holder@.len() > 0, *sandbox is Sandbox, *workspace is Workspace, *agent is Agent,
    {
        proof { reveal_strlit(""); }
        let held = lease_release_admitted(sandbox, holder);
        let of_workspace = lease_release_admitted(workspace, holder);
        let of_agent = lease_release_admitted(agent, holder);
        let unnamed = lease_release_admitted(sandbox, "");
        assert(held && !of_workspace && !of_agent && !unnamed); // checks lease_release_rule with operation_claim_client::only_a_held_sandbox_lease_is_released in sandbox_operation_claims::a_released_lease_names_its_phases
    }

    pub fn an_executing_attempt_releases_its_rollback() {
        let executing = released_phases(OpExecPhase::Executing);
        let rollback = released_phases(OpExecPhase::FencingRollback);
        let ghost exact = executing@.len() == 2 && executing@[0] is Executing && executing@[1] is FencingRollback
            && rollback@.len() == 1 && rollback@[0] is FencingRollback;
        assert(exact); // checks released_phases_rule with operation_claim_client::an_executing_attempt_releases_its_rollback in sandbox_operation_claims::a_released_lease_names_its_phases
    }

    pub fn a_lost_dispatch_ends_only_a_create() {
        let pool = lost_issuance_admitted(LostIssuance::Predecessor, MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, 4, 3);
        let own = lost_issuance_admitted(LostIssuance::Predecessor, MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, 3, 3);
        let cold = lost_issuance_admitted(LostIssuance::Predecessor, MajorOpKind::ProvisionSandbox, OpExecPhase::Executing, 4, 3);
        let settled = lost_issuance_admitted(LostIssuance::Settled, MajorOpKind::ProvisionSandbox, OpExecPhase::Executing, 3, 3);
        let revive = lost_issuance_admitted(LostIssuance::Settled, MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 4, 3);
        let rollback = lost_issuance_admitted(LostIssuance::Settled, MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback, 4, 3);
        assert(pool && !own && !cold && settled && !revive && !rollback); // checks lost_issuance_rule with operation_claim_client::a_lost_dispatch_ends_only_a_create in sandbox_operation_claims::a_lost_dispatch_ends_only_an_executing_create
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::operation_claim_rules::*;

    /// The same inputs have one answer.
    proof fn claimed_epoch_has_one_answer<E, Call4: FnOnce(u64) -> Result<u64, E>>(
        held_epoch: u64, holder: &str, member: &str, epoch: u64, after_reservations: Call4, one: Result<u64, E>, other: Result<u64, E>,
    )
        requires
            held_epoch != 0 && member@ != holder@ ==> after_reservations.requires((epoch,)) && one_result_of(after_reservations, epoch),
            claimed_epoch_rule(held_epoch, holder, member, epoch, after_reservations, one),
            claimed_epoch_rule(held_epoch, holder, member, epoch, after_reservations, other),
        ensures
            one == other,
    {
    }
}
