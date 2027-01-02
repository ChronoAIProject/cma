use cma_core_store::{
    agent_control_transaction::{restart_pin::rules::EffectRuntime, restart_plan::rules::*},
    agent_restart_predecessor::rules::StopEvidence,
};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {

fn stop(operation: &'static str) -> (stop: StopEvidence<'static>)
    ensures stop == (StopEvidence { agent: "agent", workspace: "workspace", sandbox: "sandbox", generation: 3, home: "home", boot: "boot", operation, fence: 5, completed: "time", completed_at: Some(9) }),
{
    StopEvidence { agent: "agent", workspace: "workspace", sandbox: "sandbox", generation: 3, home: "home", boot: "boot", operation, fence: 5, completed: "time", completed_at: Some(9) }
}

fn runtime(generation: u64) -> (runtime: EffectRuntime<'static>)
    ensures runtime == (EffectRuntime { sandbox: "sandbox", generation, home: "home", boot: "boot" }),
{
    EffectRuntime { sandbox: "sandbox", generation, home: "home", boot: "boot" }
}

fn only_the_seen_stopped_agent_is_a_target() {
    let seen = target_stopped(AgentStatus::Stopped, AgentStatus::Stopped, 9, 9);
    let later = target_stopped(AgentStatus::Stopped, AgentStatus::Stopped, 9, 10);
    let running = target_stopped(AgentStatus::Stopped, AgentStatus::Restarting, 9, 9);
    let other = target_stopped(AgentStatus::Ready, AgentStatus::Stopped, 9, 9);
    assert(seen && !later && !running && !other); // checks restart_plan_target_rule with restart_plan_client::only_the_seen_stopped_agent_is_a_target in restart_plan::a_restart_needs_its_own_stop_and_ready_parents
}

fn an_acknowledgement_names_its_conversation_and_worktree() {
    proof { reveal_strlit("conversation"); reveal_strlit("worktree"); reveal_strlit("other"); }
    let named = acknowledgement_named(("conversation", "worktree"), "conversation", "worktree");
    let conversation = acknowledgement_named(("other", "worktree"), "conversation", "worktree");
    let worktree = acknowledgement_named(("conversation", "other"), "conversation", "worktree");
    assert("other"@.len() != "conversation"@.len() && "other"@.len() != "worktree"@.len());
    assert(named && !conversation && !worktree); // checks restart_plan_acknowledgement_rule with restart_plan_client::an_acknowledgement_names_its_conversation_and_worktree in restart_plan::an_acknowledged_stop_names_its_conversation_and_worktree
}

fn every_parent_has_to_be_ready() {
    let whole = RestartParents { workspace: WorkspaceStatus::Ready, sandbox: SandboxStatus::Active, credential: true, operation: false, capture: false };
    let ready = parents_ready(&whole);
    let workspace = parents_ready(&RestartParents { workspace: WorkspaceStatus::Removing, ..whole });
    let sandbox = parents_ready(&RestartParents { sandbox: SandboxStatus::Paused, ..whole });
    let credential = parents_ready(&RestartParents { credential: false, ..whole });
    let operation = parents_ready(&RestartParents { operation: true, ..whole });
    let capture = parents_ready(&RestartParents { capture: true, ..whole });
    assert(ready && !workspace && !sandbox && !credential && !operation && !capture); // checks restart_plan_parents_rule with restart_plan_client::every_parent_has_to_be_ready in restart_plan::a_restart_needs_its_own_stop_and_ready_parents
}

fn only_the_stored_ground_is_continued() {
    proof { reveal_strlit("conversation"); reveal_strlit("other"); reveal_strlit("stop"); }
    let revisions = ParentRevisions { worktree: 1, workspace: 2, sandbox: 3 };
    let ground = RestartGround { conversation: Some("conversation"), stop: stop("stop"), runtime: Some(runtime(4)), revisions };
    let without = RestartGround { runtime: None, ..ground };
    let same = same_ground(&ground, &ground);
    let same_without = same_ground(&without, &without);
    let lost = same_ground(&ground, &without);
    let found = same_ground(&without, &ground);
    let moved = same_ground(&ground, &RestartGround { runtime: Some(runtime(5)), ..ground });
    let conversation = same_ground(&ground, &RestartGround { conversation: Some("other"), ..ground });
    let unnamed = same_ground(&RestartGround { conversation: None, ..ground }, &RestartGround { conversation: None, ..ground });
    let worktree = same_ground(&ground, &RestartGround { revisions: ParentRevisions { worktree: 2, ..revisions }, ..ground });
    let workspace = same_ground(&ground, &RestartGround { revisions: ParentRevisions { workspace: 3, ..revisions }, ..ground });
    let sandbox = same_ground(&ground, &RestartGround { revisions: ParentRevisions { sandbox: 4, ..revisions }, ..ground });
    let stop = same_ground(&ground, &RestartGround { stop: stop("other"), ..ground });
    assert("other"@.len() != "conversation"@.len() && "other"@.len() != "stop"@.len());
    assert(same && same_without && !lost && !found && !moved && !conversation && !unnamed && !worktree && !workspace && !sandbox && !stop); // checks restart_plan_ground_rule with restart_plan_client::only_the_stored_ground_is_continued in restart_plan::a_restart_needs_its_own_stop_and_ready_parents
}

fn ready_parents_and_the_stored_ground_are_both_needed() {
    let whole = RestartParents { workspace: WorkspaceStatus::Ready, sandbox: SandboxStatus::Active, credential: true, operation: false, capture: false };
    let ground = RestartGround { conversation: Some("conversation"), stop: stop("stop"), runtime: None, revisions: ParentRevisions { worktree: 1, workspace: 2, sandbox: 3 } };
    let moved = RestartGround { runtime: Some(runtime(4)), ..ground };
    let admitted = source_admitted(&whole, &ground, &ground);
    let busy = source_admitted(&RestartParents { capture: true, ..whole }, &ground, &ground);
    let other = source_admitted(&whole, &ground, &moved);
    assert(admitted && !busy && !other); // checks restart_plan_source_rule with restart_plan_client::ready_parents_and_the_stored_ground_are_both_needed in restart_plan::a_restart_needs_its_own_stop_and_ready_parents
}

fn an_output_stays_with_its_conversation() {
    proof { reveal_strlit("conversation"); reveal_strlit("other"); }
    let kept = KeptOutput { conversation: "conversation", incarnation: 2, after: 7 };
    let end = output_retained(&kept, Some("conversation"), Some(2), 7);
    let beyond = output_retained(&kept, Some("conversation"), Some(2), 6);
    let later = output_retained(&kept, Some("conversation"), Some(3), 7);
    let unopened = output_retained(&kept, Some("conversation"), None, 7);
    let other = output_retained(&kept, Some("other"), Some(2), 7);
    let unnamed = output_retained(&kept, None, Some(2), 7);
    assert("other"@.len() != "conversation"@.len());
    assert(end && !beyond && !later && !unopened && !other && !unnamed); // checks restart_plan_output_rule with restart_plan_client::an_output_stays_with_its_conversation in restart_plan::a_stream_stays_with_its_conversation
}

fn an_open_first_message_names_three_places() {
    let settled = first_message(false, Some(3), true, 0);
    let interrupted = first_message(true, Some(3), false, 5);
    let short = first_message(true, Some(3), false, 4);
    let empty = first_message(true, Some(0), false, 0);
    let active = first_message(true, Some(3), true, 5);
    let unknown = first_message(true, None, false, 5);
    assert(settled is Settled && interrupted == (FirstMessage::Interrupted { started: 3, ended: 4, stopped: 5 }) && short is Unsettled && empty is Unsettled && active is Unsettled && unknown is Unsettled); // checks restart_plan_message_rule with restart_plan_client::an_open_first_message_names_three_places in restart_plan::an_open_first_message_needs_an_ended_turn
}

fn the_log_proves_the_interruption_of_one_turn() {
    proof { reveal_strlit("owner"); reveal_strlit("failed"); reveal_strlit("time"); reveal_strlit("later"); }
    let log = InterruptedTurn { started: Some(3), ended: Some(3), reason: Some("owner"), stopped: "time", ended_at: Some(9), stopped_at: Some(9) };
    let proved = interruption_proved(3, &log, Some("time"));
    let turn = interruption_proved(4, &log, Some("time"));
    let started = interruption_proved(3, &InterruptedTurn { started: None, ..log }, Some("time"));
    let ended = interruption_proved(3, &InterruptedTurn { ended: Some(2), ..log }, Some("time"));
    let reason = interruption_proved(3, &InterruptedTurn { reason: Some("failed"), ..log }, Some("time"));
    let time = interruption_proved(3, &log, Some("later"));
    let running = interruption_proved(3, &log, None);
    let order = interruption_proved(3, &InterruptedTurn { ended_at: Some(10), ..log }, Some("time"));
    let unread = interruption_proved(3, &InterruptedTurn { ended_at: None, ..log }, Some("time"));
    assert("failed"@.len() != "owner"@.len() && "later"@.len() != "time"@.len());
    assert(proved && !turn && !started && !ended && !reason && !time && !running && !order && !unread); // checks restart_plan_interruption_rule with restart_plan_client::the_log_proves_the_interruption_of_one_turn in restart_plan::three_entries_prove_an_interrupted_turn
}

fn a_restart_opens_the_next_incarnation() {
    let next = next_incarnation(Some(2));
    let last = next_incarnation(Some(u64::MAX));
    let unopened = next_incarnation(None);
    assert(next == Some(3u64) && last is None && unopened is None); // checks restart_plan_incarnation_rule with restart_plan_client::a_restart_opens_the_next_incarnation in restart_plan::a_plan_reserves_the_next_incarnation
}

fn a_refused_plan_names_an_unsettled_turn() {
    let interrupted = plan_refusal(true, false);
    let active = plan_refusal(false, true);
    let neither = plan_refusal(false, false);
    assert(interrupted is TurnUnsettled && active is TurnUnsettled && neither is Conflict); // checks restart_plan_refusal_rule with restart_plan_client::a_refused_plan_names_an_unsettled_turn in restart_plan::a_refused_plan_names_its_turn
}

fn the_planned_end_bounds_the_entries() {
    let first = entry_place(7, 9, 0);
    let second = entry_place(7, 9, 1);
    let third = entry_place(7, 9, 2);
    let none = entry_place(7, 7, 0);
    let last = entry_place(u64::MAX - 1, u64::MAX, 0);
    assert(first == Some(8u64) && second == Some(9u64) && third is None && none is None && last == Some(u64::MAX)); // checks restart_plan_place_rule with restart_plan_client::the_planned_end_bounds_the_entries in restart_plan::a_plan_reserves_the_next_incarnation
}

}
