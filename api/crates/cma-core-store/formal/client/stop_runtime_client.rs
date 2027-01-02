use cma_core_store::{
    agent_control_transaction::restart_pin::rules::EffectRuntime,
    agent_receiver_pause::rules::BoundRuntime,
    agent_restart_predecessor::rules::StopEvidence,
    agent_stop_runtime::rules::*,
};
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::{AgentStatus, SandboxStatus}};
use vstd::prelude::*;

verus! {

fn slot() -> (slot: ClosedAgent<'static>)
    ensures slot == (ClosedAgent { agent: "agent", workspace: "workspace", worktree: "worktree", status: AgentStatus::Stopped, reason: Some("owner"), settled: true, revision: 7, conversation: Some("conversation"), incarnation: Some(2) }),
{
    ClosedAgent { agent: "agent", workspace: "workspace", worktree: "worktree", status: AgentStatus::Stopped, reason: Some("owner"), settled: true, revision: 7, conversation: Some("conversation"), incarnation: Some(2) }
}

fn stop() -> (stop: StopEvidence<'static>)
    ensures stop == (StopEvidence { agent: "agent", workspace: "workspace", sandbox: "sandbox", generation: 3, home: "home", boot: "first", operation: "stop", fence: 5, completed: "time", completed_at: Some(9) }),
{
    StopEvidence { agent: "agent", workspace: "workspace", sandbox: "sandbox", generation: 3, home: "home", boot: "first", operation: "stop", fence: 5, completed: "time", completed_at: Some(9) }
}

fn runtime(generation: u64, boot: &'static str) -> (runtime: EffectRuntime<'static>)
    ensures runtime == (EffectRuntime { sandbox: "sandbox", generation, home: "home", boot }),
{
    EffectRuntime { sandbox: "sandbox", generation, home: "home", boot }
}

fn only_a_settled_stop_of_the_owner_closes_a_slot() {
    proof { reveal_strlit("owner"); reveal_strlit("failed"); }
    let slot = slot();
    let owner = owner_stopped(&slot);
    let failed = owner_stopped(&ClosedAgent { reason: Some("failed"), ..slot });
    let unnamed = owner_stopped(&ClosedAgent { reason: None, ..slot });
    let working = owner_stopped(&ClosedAgent { settled: false, ..slot });
    let ready = owner_stopped(&ClosedAgent { status: AgentStatus::Ready, ..slot });
    assert("failed"@.len() != "owner"@.len());
    assert(owner && !failed && !unnamed && !working && !ready); // checks stop_runtime_owner_rule with stop_runtime_client::only_a_settled_stop_of_the_owner_closes_a_slot in stop_runtime::a_closure_counts_only_for_its_own_stop
}

fn only_a_later_start_with_another_boot_is_a_successor() {
    proof { reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("first"); reveal_strlit("later"); reveal_strlit("other"); reveal_strlit(""); }
    let first = runtime(3, "first");
    let later = runtime(4, "later");
    let follows = successor_of(&later, &first);
    let same_start = successor_of(&runtime(3, "later"), &first);
    let same_boot = successor_of(&runtime(4, "first"), &first);
    let no_boot = successor_of(&runtime(4, ""), &first);
    let other_home = successor_of(&EffectRuntime { home: "other", ..later }, &first);
    let no_home = successor_of(&EffectRuntime { home: "", ..later }, &EffectRuntime { home: "", ..first });
    let other_sandbox = successor_of(&EffectRuntime { sandbox: "other", ..later }, &first);
    assert("later"@[0] == 'l' && "first"@[0] == 'f' && "other"@.len() != "home"@.len() && "other"@.len() != "sandbox"@.len());
    assert(follows && !same_start && !same_boot && !no_boot && !other_home && !no_home && !other_sandbox); // checks stop_runtime_later_rule with stop_runtime_client::only_a_later_start_with_another_boot_is_a_successor in stop_runtime::a_closure_counts_only_for_its_own_stop
}

fn a_stop_names_its_own_runtime() {
    let found = stopped_on(&stop());
    assert(found == (EffectRuntime { sandbox: "sandbox", generation: 3, home: "home", boot: "first" })); // checks stop_runtime_origin_rule with stop_runtime_client::a_stop_names_its_own_runtime in stop_runtime::a_closure_counts_only_for_its_own_stop
}

fn a_binding_belongs_to_a_stop_by_its_start() {
    proof { reveal_strlit("first"); reveal_strlit("later"); }
    let stop = stop();
    let bound = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("first") };
    let same = binding_of_stop(&bound, &stop);
    let start = binding_of_stop(&BoundRuntime { generation: Some(4), ..bound }, &stop);
    let unset = binding_of_stop(&BoundRuntime { generation: None, ..bound }, &stop);
    let boot = binding_of_stop(&BoundRuntime { boot: Some("later"), ..bound }, &stop);
    let bare = binding_of_stop(&BoundRuntime { boot: None, ..bound }, &stop);
    assert("later"@[0] == 'l' && "first"@[0] == 'f');
    assert(same && !start && !unset && !boot && !bare); // checks stop_runtime_binding_rule with stop_runtime_client::a_binding_belongs_to_a_stop_by_its_start in stop_runtime::a_closure_counts_only_for_its_own_stop
}

fn a_closure_counts_only_for_its_own_stop() {
    proof { reveal_strlit("owner"); reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("first"); reveal_strlit("later"); reveal_strlit("second"); reveal_strlit("other"); reveal_strlit("worktree"); reveal_strlit("conversation"); reveal_strlit("stop"); }
    let (digest, short): (&[u8], &[u8]) = (&[b'a'; 64], &[b'a'; 63]);
    let (slot, stop) = (slot(), stop());
    let bound = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("first") };
    let closure = StoredClosure { stop, revision: 7, worktree: "worktree", conversation: "conversation", incarnation: 2, runtime: runtime(5, "later"), binding: bound, pause: runtime(4, "second"), revive_fence: 9, dispatch: digest, receipt: digest };
    assert("later"@[0] == 'l' && "first"@[0] == 'f' && "second"@[0] == 's' && "other"@.len() != "stop"@.len() && "other"@.len() != "worktree"@.len() && "other"@.len() != "conversation"@.len());
    let holds = closure_holds(&slot, &stop, &closure, true);
    let late = closure_holds(&slot, &stop, &closure, false);
    let another = closure_holds(&slot, &StopEvidence { operation: "other", ..stop }, &closure, true);
    let revision = closure_holds(&ClosedAgent { revision: 8, ..slot }, &stop, &closure, true);
    let worktree = closure_holds(&ClosedAgent { worktree: "other", ..slot }, &stop, &closure, true);
    let conversation = closure_holds(&ClosedAgent { conversation: Some("other"), ..slot }, &stop, &closure, true);
    let incarnation = closure_holds(&ClosedAgent { incarnation: Some(3), ..slot }, &stop, &closure, true);
    let unset = closure_holds(&ClosedAgent { incarnation: Some(0), ..slot }, &stop, &StoredClosure { incarnation: 0, ..closure }, true);
    let paused = closure_holds(&slot, &stop, &StoredClosure { pause: runtime(5, "second"), ..closure }, true);
    let earlier = closure_holds(&slot, &stop, &StoredClosure { pause: runtime(2, "second"), ..closure }, true);
    let binding = closure_holds(&slot, &stop, &StoredClosure { binding: BoundRuntime { generation: Some(4), ..bound }, ..closure }, true);
    let dispatch = closure_holds(&slot, &stop, &StoredClosure { dispatch: short, ..closure }, true);
    let receipt = closure_holds(&slot, &stop, &StoredClosure { receipt: short, ..closure }, true);
    assert(holds && !late && !another && !revision && !worktree && !conversation && !incarnation && !unset && !paused && !earlier && !binding && !dispatch && !receipt); // checks stop_runtime_closure_rule with stop_runtime_client::a_closure_counts_only_for_its_own_stop in stop_runtime::a_closure_counts_only_for_its_own_stop
}

fn a_closure_counts_only_while_its_runtime_runs() {
    let running = running_closure(Some(5u64), true);
    let gone = running_closure(Some(5u64), false);
    let none = running_closure(None::<u64>, true);
    assert(running == Some(5u64) && gone is None && none is None); // checks stop_runtime_running_rule with stop_runtime_client::a_closure_counts_only_while_its_runtime_runs in stop_runtime::a_closure_counts_only_for_its_own_stop
}

fn a_restart_takes_only_the_binding_of_its_own_closure() {
    proof { reveal_strlit("first"); reveal_strlit("later"); reveal_strlit("other"); reveal_strlit("conversation"); reveal_strlit("stop"); }
    let digest: &[u8] = &[b'a'; 64];
    let stop = stop();
    let later = runtime(5, "later");
    let bound = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("first") };
    let closure = StoredClosure { stop, revision: 7, worktree: "worktree", conversation: "conversation", incarnation: 2, runtime: later, binding: bound, pause: runtime(4, "second"), revive_fence: 9, dispatch: digest, receipt: digest };
    assert("later"@[0] == 'l' && "first"@[0] == 'f' && "other"@.len() != "stop"@.len() && "other"@.len() != "conversation"@.len());
    let named = relay_closure_named("conversation", &stop, Some(later), &closure);
    let unqualified = relay_closure_named("conversation", &stop, None, &closure);
    let elsewhere = relay_closure_named("conversation", &stop, Some(runtime(6, "later")), &closure);
    let another = relay_closure_named("conversation", &StopEvidence { operation: "other", ..stop }, Some(later), &closure);
    let conversation = relay_closure_named("other", &stop, Some(later), &closure);
    let binding = relay_closure_named("conversation", &stop, Some(later), &StoredClosure { binding: BoundRuntime { boot: Some("later"), ..bound }, ..closure });
    assert(named && !unqualified && !elsewhere && !another && !conversation && !binding); // checks stop_runtime_relay_rule with stop_runtime_client::a_restart_takes_only_the_binding_of_its_own_closure in stop_runtime::a_relay_reads_the_binding_of_its_own_stop
}

fn a_new_revive_keeps_the_pause_of_a_rolled_back_one() {
    let lost_revive = Some((MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback));
    let pause = Some((MajorOpKind::PauseSandbox, OpExecPhase::Executing));
    let committed = pause_source(SandboxStatus::Paused, pause, Some(MajorOpKind::PauseSandbox), true);
    let active = pause_source(SandboxStatus::Active, lost_revive, None, true);
    let running = pause_source(SandboxStatus::Paused, Some((MajorOpKind::ReviveSandbox, OpExecPhase::Executing)), None, true);
    let kept = pause_source(SandboxStatus::Paused, lost_revive, Some(MajorOpKind::PauseSandbox), true);
    let lost = pause_source(SandboxStatus::Paused, lost_revive, Some(MajorOpKind::PauseSandbox), false);
    let absent = pause_source(SandboxStatus::Paused, lost_revive, Some(MajorOpKind::ReviveSandbox), false);
    let bare = pause_source(SandboxStatus::Paused, lost_revive, None, false);
    assert(committed is Committed && active is Committed && running is Committed && kept is Kept && lost is Lost && absent is Absent && bare is Absent); // checks stop_runtime_pause_rule with stop_runtime_client::a_new_revive_keeps_the_pause_of_a_rolled_back_one in stop_runtime::a_new_revive_keeps_the_pause_of_a_rolled_back_one
}

fn only_the_stop_of_a_rollback_is_repaired() {
    proof { reveal_strlit("owner"); }
    let slot = slot();
    let needed = repair_needed(&slot, true, false, false);
    let unproved = repair_needed(&slot, false, false, false);
    let replaced = repair_needed(&slot, true, true, false);
    let running = repair_needed(&slot, true, false, true);
    let ready = repair_needed(&ClosedAgent { status: AgentStatus::Ready, ..slot }, true, false, false);
    assert(needed && !unproved && !replaced && !running && !ready); // checks stop_runtime_repair_rule with stop_runtime_client::only_the_stop_of_a_rollback_is_repaired in stop_runtime::a_repair_needs_a_stop_that_a_rollback_proved
}

fn a_closure_of_this_revision_is_not_repaired_again() {
    let present = closure_current(Some(7), 7);
    let later = closure_current(Some(8), 7);
    let earlier = closure_current(Some(6), 7);
    let none = closure_current(None, 7);
    assert(present && later && !earlier && !none); // checks stop_runtime_repeat_rule with stop_runtime_client::a_closure_of_this_revision_is_not_repaired_again in stop_runtime::a_repair_needs_a_stop_that_a_rollback_proved
}

fn the_binding_of_a_stop_is_replaced_or_earlier() {
    proof { reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("first"); reveal_strlit("second"); reveal_strlit("agent"); reveal_strlit("workspace"); reveal_strlit("worktree"); reveal_strlit("conversation"); reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("other"); }
    let digest: &[u8] = &[b'a'; 64];
    let (slot, stop) = (slot(), stop());
    let (origin, second) = (runtime(3, "first"), runtime(4, "second"));
    let bound = BoundRuntime { runtime: "runtime", version: "image", generation: Some(4), boot: Some("second") };
    let old = StoredClosure { stop, revision: 5, worktree: "worktree", conversation: "conversation", incarnation: 1, runtime: origin, binding: bound, pause: origin, revive_fence: 9, dispatch: digest, receipt: digest };
    assert("first"@[0] == 'f' && "second"@[0] == 's' && "other"@[0] == 'o' && "agent"@[0] == 'a' && "other"@.len() != "workspace"@.len() && "other"@.len() != "worktree"@.len() && "other"@.len() != "conversation"@.len() && "other"@.len() != "runtime"@.len() && "image"@[0] == 'i');
    let replaced = binding_source(&slot, &stop, &origin, &bound, 10, None);
    let earlier = binding_source(&slot, &stop, &second, &bound, 10, Some(&old));
    let none = binding_source(&slot, &stop, &second, &bound, 10, None);
    let runtime = binding_source(&slot, &stop, &second, &bound, 10, Some(&StoredClosure { runtime: second, ..old }));
    let agent = binding_source(&slot, &stop, &second, &bound, 10, Some(&StoredClosure { stop: StopEvidence { agent: "other", ..stop }, ..old }));
    let workspace = binding_source(&slot, &stop, &second, &bound, 10, Some(&StoredClosure { stop: StopEvidence { workspace: "other", ..stop }, ..old }));
    let worktree = binding_source(&slot, &stop, &second, &bound, 10, Some(&StoredClosure { worktree: "other", ..old }));
    let conversation = binding_source(&slot, &stop, &second, &bound, 10, Some(&StoredClosure { conversation: "other", ..old }));
    let fence = binding_source(&slot, &stop, &second, &bound, 9, Some(&old));
    let handle = binding_source(&slot, &stop, &second, &BoundRuntime { runtime: "other", ..bound }, 10, Some(&old));
    let image = binding_source(&slot, &stop, &second, &BoundRuntime { version: "other", ..bound }, 10, Some(&old));
    let start = binding_source(&slot, &stop, &EffectRuntime { boot: "first", ..second }, &bound, 10, Some(&old));
    assert(replaced == Some(BindingSource::Replaced) && earlier == Some(BindingSource::Earlier) && none is None && runtime is None && agent is None && workspace is None && worktree is None && conversation is None && fence is None && handle is None && image is None && start is None); // checks stop_runtime_source_rule with stop_runtime_client::the_binding_of_a_stop_is_replaced_or_earlier in stop_runtime::a_repair_follows_the_revives_back_to_the_stop
}

fn the_revives_since_a_stop_fit_in_one_page() {
    let next = revives_since(Some(4), 3, 100);
    let same = revives_since(Some(3), 3, 100);
    let full = revives_since(Some(101), 3, 100);
    let beyond = revives_since(Some(102), 3, 100);
    let far = revives_since(Some(u64::MAX), 0, 100);
    let earlier = revives_since(Some(2), 3, 100);
    let unset = revives_since(None, 3, 100);
    assert(next == Some(3u32) && same == Some(2u32) && full == Some(100u32) && beyond is None && far is None && earlier is None && unset is None); // checks stop_runtime_count_rule with stop_runtime_client::the_revives_since_a_stop_fit_in_one_page in stop_runtime::a_repair_reads_no_more_revives_than_one_page
}

fn a_missing_revive_is_noticed() {
    let complete = every_revive_read(3, 3);
    let missing = every_revive_read(2, 3);
    let more = every_revive_read(4, 3);
    assert(complete && !missing && !more); // checks stop_runtime_page_rule with stop_runtime_client::a_missing_revive_is_noticed in stop_runtime::a_repair_follows_the_revives_back_to_the_stop
}

fn each_event_since_the_stop_is_a_revive() {
    proof { reveal_strlit("present"); reveal_strlit("replaced"); reveal_strlit("first"); }
    assert("present"@.len() != "replaced"@.len() && "first"@.len() != "present"@.len());
    let latest = revive_expected(0, true, "present", "present", "replaced");
    let before = revive_expected(1, true, "replaced", "present", "replaced");
    let older = revive_expected(2, true, "first", "present", "replaced");
    let moved = revive_expected(0, true, "replaced", "present", "replaced");
    let swapped = revive_expected(1, true, "present", "present", "replaced");
    let restored = revive_expected(2, false, "first", "present", "replaced");
    let failed = revive_expected(0, false, "present", "present", "replaced");
    assert(latest && before && older && !moved && !swapped && !restored && !failed); // checks stop_runtime_event_rule with stop_runtime_client::each_event_since_the_stop_is_a_revive in stop_runtime::a_repair_follows_the_revives_back_to_the_stop
}

fn the_earliest_revive_gives_the_time_of_the_stop() {
    proof { reveal_strlit("present"); reveal_strlit("replaced"); reveal_strlit("first"); }
    assert("present"@.len() != "replaced"@.len());
    let latest = revive_step((0, 3), true, "present", "present", "replaced");
    let before = revive_step((1, 3), true, "replaced", "present", "replaced");
    let earliest = revive_step((2, 3), true, "first", "present", "replaced");
    let invalid = revive_step((1, 3), true, "present", "present", "replaced");
    let failed = revive_step((2, 3), false, "first", "present", "replaced");
    let only = revive_step((0, 1), true, "present", "present", "replaced");
    assert(latest is Continue && before is Continue && earliest is UseThisTime && invalid is Refuse && failed is Refuse && only is UseThisTime); // checks stop_runtime_position_rule with stop_runtime_client::the_earliest_revive_gives_the_time_of_the_stop in stop_runtime::a_repair_takes_the_time_of_the_earliest_revive
}

fn a_revive_carries_closures_only_after_its_own_pause() {
    proof { reveal_strlit("home"); reveal_strlit("first"); reveal_strlit("later"); }
    let (digest, short): (&[u8], &[u8]) = (&[b'a'; 64], &[b'a'; 63]);
    let (first, later) = (runtime(3, "first"), runtime(4, "later"));
    assert("later"@[0] == 'l' && "first"@[0] == 'f');
    let admitted = carry_admitted(&later, &first, true, true, true, digest, digest);
    let unrelated = carry_admitted(&later, &first, false, true, true, digest, digest);
    let after = carry_admitted(&later, &first, true, false, true, digest, digest);
    let gone = carry_admitted(&later, &first, true, true, false, digest, digest);
    let dispatch = carry_admitted(&later, &first, true, true, true, short, digest);
    let receipt = carry_admitted(&later, &first, true, true, true, digest, short);
    let same = carry_admitted(&first, &first, true, true, true, digest, digest);
    assert(admitted && !unrelated && !after && !gone && !dispatch && !receipt && !same); // checks stop_runtime_carry_rule with stop_runtime_client::a_revive_carries_closures_only_after_its_own_pause in stop_runtime::a_revive_carries_closures_only_after_its_own_pause
}

fn a_reopened_slot_is_not_kept_closed() {
    proof { reveal_strlit("owner"); }
    let slot = slot();
    let kept = slot_kept(&slot, false);
    let reopened = slot_kept(&slot, true);
    let ready = slot_kept(&ClosedAgent { status: AgentStatus::Ready, ..slot }, false);
    assert(kept && !reopened && !ready); // checks stop_runtime_slot_rule with stop_runtime_client::a_reopened_slot_is_not_kept_closed in stop_runtime::a_revive_carries_each_closed_slot
}

fn a_stop_is_carried_only_from_the_paused_runtime() {
    proof { reveal_strlit("first"); reveal_strlit("second"); }
    let (slot, stop) = (slot(), stop());
    let (first, second) = (runtime(3, "first"), runtime(4, "second"));
    let stopped = carried_incarnation(&slot, &stop, None, &first);
    let closed = carried_incarnation(&slot, &stop, Some(second), &second);
    let elsewhere = carried_incarnation(&slot, &stop, None, &second);
    let older = carried_incarnation(&slot, &stop, Some(second), &first);
    let unset = carried_incarnation(&ClosedAgent { incarnation: None, ..slot }, &stop, None, &first);
    let zero = carried_incarnation(&ClosedAgent { incarnation: Some(0), ..slot }, &stop, None, &first);
    assert(stopped == Some(2u64) && closed == Some(2u64) && elsewhere is None && older is None && unset is None && zero is None); // checks stop_runtime_incarnation_rule with stop_runtime_client::a_stop_is_carried_only_from_the_paused_runtime in stop_runtime::a_revive_carries_each_closed_slot
}

fn the_first_binding_of_a_stop_stays() {
    let first = first_binding(Some(3u64), 4u64);
    let paused = first_binding(None, 4u64);
    assert(first == 3 && paused == 4); // checks stop_runtime_first_rule with stop_runtime_client::the_first_binding_of_a_stop_stays in stop_runtime::a_revive_carries_each_closed_slot
}

fn no_start_between_two_revives_is_hidden() {
    proof { reveal_strlit("created"); reveal_strlit("revived"); reveal_strlit("rotated"); reveal_strlit("home_restored"); reveal_strlit("failed"); reveal_strlit("runtime_recovery_admitted"); reveal_strlit("runtime_recovery_quiesced"); }
    let search = start_search(3);
    assert("created"@[0] != "revived"@[0] && "created"@[0] != "rotated"@[0]);
    assert(search.order == -1 && search.limit == 3 && start_selected(search, "revived"@) && start_selected(search, "rotated"@) && start_selected(search, "home_restored"@) && start_selected(search, "runtime_recovery_admitted"@) && start_selected(search, "runtime_recovery_quiesced"@) && start_selected(search, "failed"@) && !start_selected(search, "created"@)); // checks stop_runtime_search_rule with stop_runtime_client::no_start_between_two_revives_is_hidden in stop_runtime::a_repair_follows_the_revives_back_to_the_stop
}

}
