use cma_core_store::agent_worker_transaction::publication_step::rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn not_before(ready: &u8, appended: &u8) -> (later: bool)
    ensures later == (*ready >= *appended),
{
    *ready >= *appended
}

fn a_publication_ends_only_its_own_step() {
    proof { reveal_strlit("m"); reveal_strlit("nn"); }
    let held = HeldStep { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing, fence: 3, owner: "m" };
    let ended = EndedStep { kind: MajorOpKind::StartAgent, latest: 3, fence: 3, holder: "m" };
    let own = ends_step(Some(&held), &ended);
    let none = ends_step(None, &ended);
    let stop = ends_step(Some(&held), &EndedStep { kind: MajorOpKind::StopAgent, latest: 3, fence: 3, holder: "m" });
    let older = ends_step(Some(&held), &EndedStep { kind: MajorOpKind::StartAgent, latest: 4, fence: 3, holder: "m" });
    let other = ends_step(Some(&held), &EndedStep { kind: MajorOpKind::StartAgent, latest: 3, fence: 3, holder: "nn" });
    let rolled = HeldStep { kind: MajorOpKind::StartAgent, phase: OpExecPhase::FencingRollback, fence: 3, owner: "m" };
    let ending = ends_step(Some(&rolled), &ended);
    assert(own && !none && !stop && !older && !other && !ending); // checks ended_step_rule with publication_step_client::a_publication_ends_only_its_own_step in publication_step::a_publication_ends_only_its_own_step
}

fn a_stop_ends_a_stopping_agent() {
    let stops = stop_published(AgentStatus::Stopping, AgentStatus::Stopped, true);
    let unnumbered = stop_published(AgentStatus::Stopping, AgentStatus::Stopped, false);
    let running = stop_published(AgentStatus::Ready, AgentStatus::Stopped, true);
    let failed = stop_published(AgentStatus::Stopping, AgentStatus::Failed, true);
    assert(stops && !unnumbered && !running && !failed); // checks published_stop_rule with publication_step_client::a_stop_ends_a_stopping_agent in publication_step::a_stop_ends_a_stopping_agent
}

fn a_workspace_is_bound_once() {
    proof { reveal_strlit(""); reveal_strlit("m"); }
    let start = AgentStatus::Starting;
    let first = binds_base(start, true, &BaseWrite { stored_base: "", stored_revision: 4, next: Some((4, "m")) });
    let again = binds_base(start, true, &BaseWrite { stored_base: "m", stored_revision: 4, next: Some((4, "m")) });
    let moved = binds_base(start, true, &BaseWrite { stored_base: "", stored_revision: 5, next: Some((4, "m")) });
    let empty = binds_base(start, true, &BaseWrite { stored_base: "", stored_revision: 4, next: Some((4, "")) });
    let none = binds_base(start, true, &BaseWrite { stored_base: "", stored_revision: 4, next: None });
    assert(first && !again && !moved && !empty && !none); // checks bound_base_rule with publication_step_client::a_workspace_is_bound_once in publication_step::a_workspace_is_bound_once
}

fn an_untouched_startup_waits_again() {
    let start = AgentStatus::Starting;
    let step = WaitedStep { current: start, next: start, starts: true, untouched: true, logs: 0, writes_worktree: false, writes_event: false };
    let waits = waits_again(&step, &5u8, &5u8, not_before);
    let early = waits_again(&step, &4u8, &5u8, not_before);
    let logged = waits_again(&WaitedStep { logs: 1, ..step }, &5u8, &5u8, not_before);
    let touched = waits_again(&WaitedStep { untouched: false, ..step }, &5u8, &5u8, not_before);
    assert(waits && !early && !logged && !touched); // checks repeated_wait_rule with publication_step_client::an_untouched_startup_waits_again in publication_step::an_untouched_startup_waits_again
}

fn an_effect_free_publication_needs_a_live_lease() {
    let startup = needs_live_lease(true, false, true, false);
    let touched_startup = needs_live_lease(true, false, false, true);
    let stop = needs_live_lease(false, true, false, true);
    let untouched_stop = needs_live_lease(false, true, true, true);
    let proved_stop = needs_live_lease(false, true, false, false);
    assert(startup && !touched_startup && stop && !untouched_stop && !proved_stop); // checks publication_live_lease_rule with publication_step_client::an_effect_free_publication_needs_a_live_lease in publication_step::an_effect_free_publication_needs_a_live_lease
}

/// The same inputs have one answer.
proof fn waits_again_has_one_answer<T, Call3: FnOnce(&T, &T) -> bool>(
    step: &WaitedStep, ready: &T, appended: &T, not_before: Call3, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result_for(not_before, ready, appended),
        repeated_wait_rule(step, ready, appended, not_before, one),
        repeated_wait_rule(step, ready, appended, not_before, other),
    ensures
        one == other,
{
}

}
