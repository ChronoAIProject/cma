use cma_sandbox_ops::worker::lifecycle::reopen_rules::*;

verus! {

pub fn check_reopen_attempt_policy_rule(operation_deadline: i64, rollback_deadline: i64) {
    let rollback = reopen_attempt_policy(ReopenAttempt::UpdateRollback { deadline_at_ms: rollback_deadline }, operation_deadline);
    assert(rollback == (ReopenOperation::Update, false, rollback_deadline)); // checks reopen_attempt_policy_rule with check_reopen_attempt_policy_rule in reopen::reopen_attempt_policy_rule
    let target = reopen_attempt_policy(ReopenAttempt::UpdateTarget, 100);
    assert(target == (ReopenOperation::Update, true, 100));
    let revive = reopen_attempt_policy(ReopenAttempt::Revive, 200);
    assert(revive == (ReopenOperation::Revive, true, 200));
}

pub fn check_reopen_action_rule() {
    let rollback = reopen_action(ReopenOperation::Update, false);
    assert(rollback == Some("update.rollback.restore_reopen_batch")); // checks reopen_action_rule with check_reopen_action_rule in reopen::reopen_action_rule
    let refusal = reopen_action(ReopenOperation::Revive, false);
    assert(refusal.is_none());
}

pub fn check_reopen_admission_rule(facts: ReopenAdmission<'_>) {
    let ghost now = facts.now_ms;
    let ghost deadline = facts.attempt_deadline_ms;
    let allowed = admits_reopen(facts);
    assert(allowed ==> now < deadline); // checks reopen_admission_rule with check_reopen_admission_rule in reopen::reopen_admission_rule
    let boot = &[b'a'; 32];
    let boot: &[u8] = boot;
    proof {
        reveal_strlit("sandbox");
        assert(boot@ =~= Seq::new(32, |_: int| b'a'));
    }
    let exact = admits_reopen(ReopenAdmission {
        operation_matches: true, phase_matches: true, home_valid: true, now_ms: 80,
        lease_until_ms: 110, attempt_deadline_ms: 100, owner_epoch: 1, sandbox_id: "sandbox",
        generation: 1, boot_id: boot,
    });
    assert(exact);
    let expired = admits_reopen(ReopenAdmission {
        operation_matches: true, phase_matches: true, home_valid: true, now_ms: 100,
        lease_until_ms: 110, attempt_deadline_ms: 100, owner_epoch: 1, sandbox_id: "sandbox",
        generation: 1, boot_id: boot,
    });
    assert(!expired);
}

pub fn check_reopen_origin_rule(fence: u64, recorded: &str, attempted: &str) {
    let current = reopen_origin_matches(fence, recorded, attempted);
    assert(current ==> fence > 0 && recorded@ == attempted@); // checks reopen_origin_rule with check_reopen_origin_rule in reopen::reopen_origin_rule
    let exact = reopen_origin_matches(4, "recorded", "recorded");
    assert(exact);
    let absent = reopen_origin_matches(0, "recorded", "recorded");
    assert(!absent);
}

pub fn check_reopen_slot_rule(slot: ReopenSlot<'_>, previous: Option<&str>, agent: &str) {
    let allowed = admits_reopen_slot(slot, "sandbox", agent, "original", previous);
    assert(allowed ==> previous.is_none() || previous.unwrap()@ != agent@); // checks reopen_slot_rule with check_reopen_slot_rule in reopen::reopen_slot_rule
    proof { reveal_strlit("original"); }
    let slot = ReopenSlot { sandbox_id: "sandbox", agent_id: "agent", paused: true, conversation: Some("original") };
    let accepted = admits_reopen_slot(slot, "sandbox", "agent", "original", None);
    assert(accepted);
    let slot = ReopenSlot { sandbox_id: "sandbox", agent_id: "agent", paused: true, conversation: Some("original") };
    let duplicate = admits_reopen_slot(slot, "sandbox", "agent", "original", Some("agent"));
    assert(!duplicate);
}

pub fn check_reopen_position_rule(expected: ReopenPosition<'_>, observed: ReopenPosition<'_>) {
    let ghost sequence = expected.sequence;
    let ghost observed_sequence = observed.sequence;
    let exact = reopen_position_matches(expected, observed);
    assert(exact ==> sequence == observed_sequence); // checks reopen_position_rule with check_reopen_position_rule in reopen::reopen_position_rule
    let expected = ReopenPosition { agent_id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree", revision: 1, conversation: Some("conversation"), sequence: 33, generation: Some(3) };
    let observed = ReopenPosition { agent_id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree", revision: 1, conversation: Some("conversation"), sequence: 33, generation: Some(3) };
    let exact = reopen_position_matches(expected, observed);
    assert(exact);
    let expected = ReopenPosition { agent_id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree", revision: 1, conversation: Some("conversation"), sequence: 33, generation: Some(3) };
    let observed = ReopenPosition { agent_id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree", revision: 1, conversation: Some("conversation"), sequence: 34, generation: Some(3) };
    let advanced = reopen_position_matches(expected, observed);
    assert(!advanced);
}

pub fn check_reopen_custody_rule(admitted: ReopenClaim<'_>, current: ReopenClaim<'_>) {
    let ghost expected_fence = admitted.fence;
    let ghost current_fence = current.fence;
    let verdict = reopen_custody(admitted, current, false, false, 10, 9, 8);
    assert(current_fence != expected_fence ==> verdict == ReopenCustody::StaleFence(current_fence)); // checks reopen_custody_rule with check_reopen_custody_rule in reopen::reopen_custody_rule
    let admitted = ReopenClaim { fence: 4, operation_id: "operation", owner: "owner", deadline_ms: 100, epoch: 4 };
    let current = ReopenClaim { fence: 4, operation_id: "operation", owner: "owner", deadline_ms: 100, epoch: 4 };
    let valid = reopen_custody(admitted, current, true, true, 50, 80, 100);
    assert(valid == ReopenCustody::Current);
    let admitted = ReopenClaim { fence: 4, operation_id: "operation", owner: "owner", deadline_ms: 100, epoch: 4 };
    let successor = ReopenClaim { fence: 5, operation_id: "operation", owner: "other", deadline_ms: 100, epoch: 5 };
    let stale = reopen_custody(admitted, successor, true, false, 101, 120, 100);
    assert(stale == ReopenCustody::StaleFence(5));
}

pub fn check_reopen_dispatch_rule(recorded: (&str, &str), requested: (&str, &str)) {
    let accepted = reopen_dispatch_matches(recorded, requested);
    assert(accepted ==> recorded.0@ == requested.0@ && recorded.1@ == requested.1@); // checks reopen_dispatch_rule with check_reopen_dispatch_rule in reopen::reopen_dispatch_rule
    let exact = reopen_dispatch_matches(("handle", "digest"), ("handle", "digest"));
    assert(exact);
    let changed = reopen_dispatch_matches(("handle", "digest"), ("handle", "other"));
    assert(!changed);
}

pub fn check_reopen_receiver_rule(expected: &str, observed: &str, pending: bool) {
    let ready = reopen_receiver_ready(expected, observed, true, true, pending);
    assert(ready ==> expected@ == observed@ && !pending); // checks reopen_receiver_rule with check_reopen_receiver_rule in reopen::reopen_receiver_rule
    let exact = reopen_receiver_ready("boot", "boot", true, true, false);
    assert(exact);
    let changed = reopen_receiver_ready("boot", "replacement", true, true, false);
    assert(!changed);
}

pub fn check_reopen_participants_rule(admitted: usize, paused: usize, exact: bool) {
    let allowed = reopen_participants_match(admitted, paused, exact);
    assert(allowed ==> admitted == paused && exact); // checks reopen_participants_rule with check_reopen_participants_rule in reopen::reopen_participants_rule
    let complete = reopen_participants_match(2, 2, true);
    assert(complete);
    let added = reopen_participants_match(2, 3, true);
    assert(!added);
}

pub fn check_reopen_handle_rule(dispatched: &str, current: &str) {
    let exact = reopen_handle_matches(dispatched, current);
    assert(exact ==> dispatched@ == current@); // checks reopen_handle_rule with check_reopen_handle_rule in reopen::reopen_handle_rule
    let same = reopen_handle_matches("handle", "handle");
    assert(same);
    let changed = reopen_handle_matches("handle", "new-handle");
    assert(!changed);
}

pub fn check_reopen_provenance_rule(recorded: Option<ReopenReceiver<'_>>, observed: ReopenReceiver<'_>) {
    let ghost original = recorded;
    let ghost boot = observed.boot;
    let allowed = reopen_provenance_matches(recorded, observed);
    assert(allowed ==> original.is_some() && original.unwrap().boot@ == boot@); // checks reopen_provenance_rule with check_reopen_provenance_rule in reopen::reopen_provenance_rule
    let recorded = ReopenReceiver { sandbox: "sandbox", generation: 7, home: "home", boot: "boot", originating_fence: 4 };
    let observed = ReopenReceiver { sandbox: "sandbox", generation: 7, home: "home", boot: "boot", originating_fence: 4 };
    let exact = reopen_provenance_matches(Some(recorded), observed);
    assert(exact);
    let recorded = ReopenReceiver { sandbox: "sandbox", generation: 7, home: "home", boot: "boot", originating_fence: 4 };
    let observed = ReopenReceiver { sandbox: "sandbox", generation: 7, home: "home", boot: "replacement", originating_fence: 4 };
    let changed = reopen_provenance_matches(Some(recorded), observed);
    assert(!changed);
}

pub fn check_native_reopen_choice(expected: &str, different: &str, fence: u64) {
    let candidate = Some((fence, expected));
    let usable = native_reopen_choices(candidate, expected, fence, None, None);
    let foreign = native_reopen_choices(candidate, different, fence, None, None);
    let absent = native_reopen_choices(None, expected, fence, None, None);
    let stale = native_reopen_choices(Some((4u64, expected)), expected, 3, None, None);
    let applied = native_reopen_choices(candidate, expected, fence, Some(0), None);
    let busy = native_reopen_choices(candidate, expected, fence, None, Some(0));
    assert(usable && foreign == (different@ == expected@) && !absent && !stale && !applied && !busy); // checks native_reopen_choice_rule with check_native_reopen_choice in reopen::native_reopen_choice_rule
}
}
