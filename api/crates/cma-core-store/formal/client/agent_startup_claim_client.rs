use cma_core_store::agent_log_segments::startup_failure::claim_rules::*;
use cma_operation_runner::receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {

fn equal(left: &ActiveOpLease, right: &ActiveOpLease) -> (same: bool)
    ensures same,
{
    true
}

fn different(left: &ActiveOpLease, right: &ActiveOpLease) -> (same: bool)
    ensures !same,
{
    false
}

fn slot(lease: &ActiveOpLease, epoch: u64, fence: u64) -> (context: ReceiverClaim<'_>)
    ensures
        (context.sandbox@, context.epoch, context.generation) == ("sandbox"@, epoch, 2u64),
        context.resource matches ReceiverResource::Agent(id) && id@ == "agent"@,
        context.target matches ReceiverQuiescence::AgentSlot { runtime, boot, slot, fence: held }
            && (runtime@, boot@, slot@, held) == ("runtime"@, "boot"@, "agent"@, fence),
{
    ReceiverClaim {
        sandbox: "sandbox", resource: ReceiverResource::Agent("agent"),
        target: ReceiverQuiescence::AgentSlot { runtime: "runtime", boot: "boot", slot: "agent", fence },
        lease, epoch, generation: 2, attempt: 1,
    }
}

pub fn a_rollback_needs_the_claimed_lease_rows_receiver_and_slot(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is StartAgent, lease_facts(lease).2 == 7,
{
    let agent = ClaimedAgent {
        id: "agent", status: AgentStatus::Starting, sandbox: "sandbox", workspace: "workspace", worktree: "worktree",
    };
    let parents = ClaimedParents {
        sandbox: "sandbox", workspace: "workspace", worktree: "worktree", worktree_agent: Some("agent"),
    };
    let own = startup_claim_matches((lease, lease), &agent, &parents,
        Some(ClaimedRuntime { id: "runtime", boot: Some("boot"), generation: Some(2) }), Some(4), &slot(lease, 4, 7), equal);
    let stale = startup_claim_matches((lease, lease), &agent, &parents,
        Some(ClaimedRuntime { id: "runtime", boot: Some("boot"), generation: Some(2) }), Some(4), &slot(lease, 4, 8), equal);
    let taken = startup_claim_matches((lease, lease), &agent, &parents,
        Some(ClaimedRuntime { id: "runtime", boot: Some("boot"), generation: Some(2) }), Some(4), &slot(lease, 5, 7), equal);
    let unbooted = startup_claim_matches((lease, lease), &agent, &parents,
        Some(ClaimedRuntime { id: "runtime", boot: None, generation: Some(2) }), Some(4), &slot(lease, 4, 7), equal);
    let unbound = startup_claim_matches((lease, lease), &agent, &parents, None, Some(4), &slot(lease, 4, 7), equal);
    let renewed = startup_claim_matches((lease, lease), &agent, &parents,
        Some(ClaimedRuntime { id: "runtime", boot: Some("boot"), generation: Some(2) }), Some(4), &slot(lease, 4, 7), different);
    assert(own && !stale && !taken && !unbooted && !unbound && !renewed); // checks startup_claim_rule with agent_startup_claim_client::a_rollback_needs_the_claimed_lease_rows_receiver_and_slot in agent_startup_claim::every_fact_of_the_claim_must_match
}

pub fn only_the_running_operation_holds_its_startup(held: bool) {
    let yes = || -> (admitted: bool) ensures admitted == true, { true };
    let maybe = || -> (admitted: bool) ensures admitted == held, { held };
    let leased = hold_admitted(OpExecPhase::Executing, maybe, yes, yes);
    let claimed = hold_admitted(OpExecPhase::Executing, yes, maybe, yes);
    let current = hold_admitted(OpExecPhase::Executing, yes, yes, maybe);
    let ending = hold_admitted(OpExecPhase::FencingRollback, yes, yes, yes);
    assert(leased == held && claimed == held && current == held && !ending); // checks startup_hold_admission_rule with agent_startup_claim_client::only_the_running_operation_holds_its_startup in agent_startup_claim::only_the_running_operation_holds_its_startup
}

pub fn only_an_execution_ends_at_its_deadline() {
    let (executing, rollback) = (lease_clock(OpExecPhase::Executing), lease_clock(OpExecPhase::FencingRollback));
    assert(executing is LiveBeforeDeadline && rollback is Live); // checks startup_clock_rule with agent_startup_claim_client::only_an_execution_ends_at_its_deadline in agent_startup_claim::a_claim_filter_waits_for_the_clock_of_its_phase
}

pub fn a_startup_writes_only_below_its_claimed_parents(current: bool) {
    let equal = |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b };
    let scope = || -> (held: bool) ensures held == current, { current };
    let claimed = StartupParents { sandbox_fence: Some(4), workspace_fence: None, runtime: &1u8, home: &2u8, workspace: &3u8, worktree: &4u8 };
    let own = parents_admit(&claimed, &claimed, (equal, equal, equal, equal), scope);
    let fenced = StartupParents { sandbox_fence: Some(5), workspace_fence: None, runtime: &1u8, home: &2u8, workspace: &3u8, worktree: &4u8 };
    let taken = parents_admit(&fenced, &claimed, (equal, equal, equal, equal), scope);
    let moved = StartupParents { sandbox_fence: Some(4), workspace_fence: None, runtime: &1u8, home: &2u8, workspace: &5u8, worktree: &4u8 };
    let changed = parents_admit(&moved, &claimed, (equal, equal, equal, equal), scope);
    assert(own == current && !taken && !changed); // checks startup_parents_rule with agent_startup_claim_client::a_startup_writes_only_below_its_claimed_parents in agent_startup_claim::a_startup_writes_only_below_its_claimed_parents
}

/// The same inputs have one answer.
proof fn startup_claim_matches_has_one_answer<'a, F: Fn(&'a ActiveOpLease, &'a ActiveOpLease) -> bool>(
    leases: (&'a ActiveOpLease, &'a ActiveOpLease), agent: &ClaimedAgent<'_>, parents: &ClaimedParents<'_>, runtime: Option<ClaimedRuntime<'_>>, receiver: Option<u64>, context: &ReceiverClaim<'_>, same_lease: F, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result_for(same_lease, leases.0, leases.1),
        startup_claim_rule(leases, agent, parents, runtime, receiver, context, same_lease, one),
        startup_claim_rule(leases, agent, parents, runtime, receiver, context, same_lease, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn hold_admitted_has_one_answer<Call1: FnOnce() -> bool, Call2: FnOnce() -> bool, Call3: FnOnce() -> bool>(
    phase: OpExecPhase, same_lease: Call1, claimed: Call2, current: Call3, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result(same_lease), cma_core_store::rules::answers_one_result(claimed),
        cma_core_store::rules::answers_one_result(current),
        startup_hold_admission_rule(phase, same_lease, claimed, current, one),
        startup_hold_admission_rule(phase, same_lease, claimed, current, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn parents_admit_has_one_answer<
    R, H, W, T, Same1: FnOnce(&R, &R) -> bool, Same2: FnOnce(&H, &H) -> bool, Same3: FnOnce(&W, &W) -> bool,
    Same4: FnOnce(&T, &T) -> bool, Call3: FnOnce() -> bool,
>(
    held: &StartupParents<'_, R, H, W, T>, claimed: &StartupParents<'_, R, H, W, T>, same: (
        Same1,
        Same2,
        Same3,
        Same4,
    ), current: Call3, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result_for(same.0, held.runtime, claimed.runtime),
        cma_core_store::rules::answers_one_result_for(same.1, held.home, claimed.home),
        cma_core_store::rules::answers_one_result_for(same.2, held.workspace, claimed.workspace),
        cma_core_store::rules::answers_one_result_for(same.3, held.worktree, claimed.worktree),
        cma_core_store::rules::answers_one_result(current),
        startup_parents_rule(held, claimed, same, current, one),
        startup_parents_rule(held, claimed, same, current, other),
    ensures
        one == other,
{
}

}
