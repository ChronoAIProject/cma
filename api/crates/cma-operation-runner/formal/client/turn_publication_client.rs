use cma_operation_runner::turn_publication::*;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use vstd::prelude::*;

verus! {

pub fn input_checks_every_retained_sequence() {
    let empty: &[PublicationLog] = &[];
    let logs: &[PublicationLog] = &[PublicationLog::Other, PublicationLog::Input];
    let old: &[u64] = &[3, 7];
    let exact: &[u64] = &[7, 3];
    let newer: &[u64] = &[7, 4];
    let base = InputChange {
        logs: empty,
        old_operation: Some(9),
        new_operation: Some(9),
        old_queue: old,
        new_queue: exact,
        old_first_message: Some((1, 2)),
        new_first_message: Some((1, 2)),
    };
    proof {
        assert(old@ == seq![3u64, 7u64]);
        assert(exact@ == seq![7u64, 3u64]);
        assert(newer@ == seq![7u64, 4u64]);
        assert(queued_sequence_present(old, 3, true));
        assert(queued_sequence_present(old, 7, true));
        assert(!queued_sequence_present(old, 4, true));
        assert(forall|i: int| 0 <= i < exact.len() ==> queued_sequence_present(old, #[trigger] exact[i], true));
        assert(!log_admits_input(empty));
        assert(log_admits_input(logs));
        assert(exact.len() == 2 && newer[1int] == 4);
    }
    let unchanged = claimed_input(base);
    let new_tail = InputChange { new_queue: newer, ..base };
    proof {
        assert(exists|i: int| 0 <= i < new_tail.new_queue.len()
            && !queued_sequence_present(new_tail.old_queue, #[trigger] new_tail.new_queue[i], true)) by {
            assert(new_tail.new_queue[1int] == 4);
        }
    }
    let tail = claimed_input(new_tail);
    let owner_log = claimed_input(InputChange { logs, ..base });
    let operation = claimed_input(InputChange { new_operation: Some(10), ..base });
    let first_message = claimed_input(InputChange { new_first_message: Some((1, 3)), ..base });
    let removed = claimed_input(InputChange { new_operation: None, new_first_message: None, ..base });
    assert(!unchanged && tail && owner_log && operation && first_message && !removed); // checks claimed_input_result as claimed_input_result with turn_publication_client::input_checks_every_retained_sequence in turn_publication::input_checks_every_retained_sequence
}

pub fn blocked_policy_keeps_only_existing_input() {
    let output = claimed_timeout_allows(true, false, true);
    let new_input = claimed_timeout_allows(true, true, true);
    let new_policy = claimed_timeout_allows(true, false, false);
    let open = claimed_timeout_allows(false, true, false);
    assert(output && !new_input && !new_policy && open); // checks claimed_timeout_result as claimed_timeout_result with turn_publication_client::blocked_policy_keeps_only_existing_input in turn_publication::blocked_policy_keeps_only_existing_input
}

pub fn admission_requires_exact_skill_and_exclusive_fence() {
    let bare = ClaimedAdmission {
        work_changed: false,
        skill_admission: false,
        skill: None,
        skill_log: None,
        parent_status: Some(SandboxStatus::Active),
        title_changed: false,
        input: false,
        guard: false,
        settings: false,
        execution: false,
        trigger: false,
    };
    let exact = ClaimedAdmission {
        work_changed: true,
        skill_admission: true,
        skill: Some("read"),
        skill_log: Some(SkillLog { id: "read", pending: true }),
        guard: true,
        ..bare
    };
    let keep = claimed_admission(bare);
    let read = claimed_admission(exact);
    let drift = claimed_admission(ClaimedAdmission {
        skill_log: Some(SkillLog { id: "write", pending: true }),
        ..exact
    });
    let both = claimed_admission(ClaimedAdmission { execution: true, trigger: true, ..exact });
    let settings = claimed_admission(ClaimedAdmission { settings: true, ..exact });
    let ordinary = claimed_admission(ClaimedAdmission { guard: true, ..bare });
    let missing_guard = claimed_admission(ClaimedAdmission { input: true, ..bare });
    let ghost observed = keep is Unguarded && read == ClaimedAdmissionStep::CheckParent(true)
        && drift is Conflict && both is Conflict && settings is Conflict
        && ordinary == ClaimedAdmissionStep::CheckParent(false) && missing_guard is Conflict;
    assert(observed); // checks claimed_admission_result as claimed_admission_result with turn_publication_client::admission_requires_exact_skill_and_exclusive_fence in turn_publication::admission_requires_exact_skill_and_exclusive_fence
}

pub fn parent_backlinks_outrank_checkpoint_and_checkpoint_outranks_phase() {
    let scope = PublicationScope { sandbox: "sandbox", owner: "owner" };
    let foreign = PublicationScope { owner: "wrong", ..scope };
    let parent = ClaimedParent {
        scope,
        status: SandboxStatus::Paused,
        checkpoint_capture: true,
        queue_recovery: true,
    };
    let missing = claimed_parent(None, scope, scope, true);
    let drift = claimed_parent(Some(parent), scope, foreign, true);
    let checkpoint = claimed_parent(Some(parent), scope, scope, false);
    let paused = claimed_parent(Some(ClaimedParent { checkpoint_capture: false, ..parent }), scope, scope, false);
    let active = ClaimedParent { status: SandboxStatus::Active, checkpoint_capture: false, ..parent };
    let recover = claimed_parent(Some(active), scope, scope, false);
    let unrelated = claimed_parent(Some(ClaimedParent { queue_recovery: false, ..active }), scope, scope, false);
    let ghost observed = missing is Conflict && drift is Conflict && checkpoint is CheckpointInProgress
        && paused is Conflict && recover is CheckGuard && unrelated is Conflict;
    assert(observed); // checks claimed_parent_result as claimed_parent_result with turn_publication_client::parent_backlinks_outrank_checkpoint_and_checkpoint_outranks_phase in turn_publication::parent_backlinks_outrank_checkpoint_and_checkpoint_outranks_phase
}

pub fn ordinary_timeout_reads_the_exact_terminal_and_rejects_stray_events() {
    let logs: &[PublicationLog] = &[PublicationLog::Other, PublicationLog::TurnEnd(4), PublicationLog::TurnEnd(7)];
    let external: &[PublicationLog] = &[PublicationLog::Other, PublicationLog::ExternalApproval];
    let same = ordinary_timeout(true, Some(7), Some(7), Some(7), logs);
    let stray = ordinary_timeout(true, None, None, None, external);
    let no_policy = ordinary_timeout(false, None, Some(7), None, logs);
    let wrong = ordinary_timeout(false, Some(8), Some(8), None, logs);
    let still_active = ordinary_timeout(false, Some(7), Some(7), Some(7), logs);
    let closed = ordinary_timeout(false, Some(7), Some(7), None, logs);
    let ghost observed = same is Accept && stray is Conflict && no_policy is Conflict && wrong is Conflict
        && still_active is Conflict && closed is Supersede;
    assert(observed); // checks ordinary_timeout_result as ordinary_timeout_result with turn_publication_client::ordinary_timeout_reads_the_exact_terminal_and_rejects_stray_events in turn_publication::ordinary_timeout_reads_the_exact_terminal_and_rejects_stray_events
}

pub fn timeout_replay_skips_the_old_command_only_on_its_own_failed_action() {
    let old = 5u64;
    let newer = 6u64;
    let timeout = RetainedTimeout { action: "settled", blocks_dispatch: true };
    let equal = |a: &u64, b: &u64| -> (same: bool)
        ensures same <==> *a == *b,
    { *a == *b };
    let not_reached = |_: &u64, _: &u64| -> (answer: bool)
        requires false,
    { false };
    let replay = timeout_settlement(Some(timeout), "settled", true, &newer, &old, not_reached);
    let wrong_action = timeout_settlement(Some(timeout), "different", true, &newer, &old, equal);
    let live = timeout_settlement(Some(timeout), "settled", false, &newer, &old, equal);
    let read = timeout_settlement(None, "settled", false, &old, &old, equal);
    assert(replay is Replay && wrong_action is Conflict && live is Conflict && read is ReadLane); // checks timeout_settlement_result as timeout_settlement_result with turn_publication_client::timeout_replay_skips_the_old_command_only_on_its_own_failed_action in turn_publication::timeout_replay_skips_the_old_command_only_on_its_own_failed_action
}

pub fn memory_tail_then_revision_then_sequence_keep_their_exact_refusals() {
    let current = PublicationPosition {
        status: AgentStatus::Working,
        revision: 5,
        sequence: 7,
        conversation: Some("prompt"),
        generation: Some(3),
    };
    let exact = ClaimedPosition {
        current,
        next: PublicationPosition { revision: 6, sequence: 8, ..current },
        log_tail: 7,
        expected_revision: 5,
        expected_sequence: 7,
        count: Some(1),
        timestamp: Some(0),
        generation: 3,
    };
    let valid = claimed_position(exact);
    let tail = claimed_position(ClaimedPosition { log_tail: 9, expected_revision: u64::MAX, ..exact });
    let revision = claimed_position(ClaimedPosition { expected_revision: u64::MAX, expected_sequence: u64::MAX, ..exact });
    let seq = claimed_position(ClaimedPosition { expected_sequence: u64::MAX, ..exact });
    let generation = claimed_position(ClaimedPosition { generation: 4, ..exact });
    let ghost observed = valid is CheckAgent && tail is SequenceConflict && revision is Conflict
        && seq is SequenceConflict && generation is Conflict;
    assert(observed); // checks claimed_position_result as claimed_position_result with turn_publication_client::memory_tail_then_revision_then_sequence_keep_their_exact_refusals in turn_publication::memory_tail_then_revision_then_sequence_keep_their_exact_refusals
}

pub fn supersession_requires_two_exact_records() {
    let old = 2u64;
    let changed = 3u64;
    let equal = |a: &u64, b: &u64| -> (same: bool)
        ensures same <==> *a == *b,
    { *a == *b };
    let both = publication_record_matches(Some(&old), Some(&old), equal);
    let different = publication_record_matches(Some(&old), Some(&changed), equal);
    let absent = publication_record_matches::<u64, _>(None, None, equal);
    assert(both && !different && !absent); // checks publication_record_matches_result as publication_record_matches_result with turn_publication_client::supersession_requires_two_exact_records in turn_publication::supersession_requires_two_exact_records
}

pub fn approvals_preserve_the_last_payload_and_order() {
    let left = 3u64;
    let right = 5u64;
    let different = 7u64;
    let expected: &[&u64] = &[&left, &right];
    let copied: &[&u64] = &[&left, &right];
    let changed: &[&u64] = &[&left, &different];
    let reversed: &[&u64] = &[&right, &left];
    let short: &[&u64] = &[&left];
    let equal = |a: &u64, b: &u64| -> (same: bool)
        ensures same <==> *a == *b,
    { *a == *b };
    let _ = equal(expected[0], copied[0]);
    let _ = equal(expected[1], copied[1]);
    let _ = equal(expected[1], changed[1]);
    let _ = equal(expected[0], reversed[0]);
    proof {
        assert(approval_prefix(expected, copied, equal, 2));
        assert(!approval_prefix(expected, changed, equal, 2));
        assert(!approval_prefix(expected, reversed, equal, 2));
    }
    let same = approval_publication_matches(expected, copied, equal);
    let tail = approval_publication_matches(expected, changed, equal);
    let order = approval_publication_matches(expected, reversed, equal);
    let missing = approval_publication_matches(expected, short, equal);
    assert(same && !tail && !order && !missing); // checks approval_publication_result as approval_publication_result with turn_publication_client::approvals_preserve_the_last_payload_and_order in turn_publication::approvals_preserve_the_last_payload_and_order
}


pub fn recovery_uses_first_unfinished_queue_entry() {
    let queue: &[Option<u64>] = &[None, Some(5), Some(7)];
    let delivered: &[Option<u64>] = &[None, None];
    let selected = claimed_queue_head(queue);
    let empty = claimed_queue_head(delivered);
    assert(selected == Some(5) && empty.is_none()); // checks claimed_queue_head_result as claimed_queue_head_result with turn_publication_client::recovery_uses_first_unfinished_queue_entry in turn_publication::recovery_uses_first_unfinished_queue_entry
}

pub fn recovery_requires_exact_agent_and_single_log() {
    let expected = 4u64;
    let other = 5u64;
    let log = 7u64;
    let rows: &[u64] = &[7];
    let different: &[u64] = &[8];
    let extra: &[u64] = &[7, 9];
    let equality = |a: &u64, b: &u64| -> (same: bool)
        ensures same <==> *a == *b,
    { *a == *b };
    let _ = equality(&expected, &expected);
    let _ = equality(&expected, &other);
    let _ = equality(&log, &rows[0]);
    let _ = equality(&log, &different[0]);
    let exact = claimed_queue_postimage(&expected, &expected, &log, rows, equality, equality);
    let agent = claimed_queue_postimage(&expected, &other, &log, rows, equality, equality);
    let changed = claimed_queue_postimage(&expected, &expected, &log, different, equality, equality);
    let tail = claimed_queue_postimage(&expected, &expected, &log, extra, equality, equality);
    assert(exact && !agent && !changed && !tail); // checks claimed_queue_postimage_result as claimed_queue_postimage_result with turn_publication_client::recovery_requires_exact_agent_and_single_log in turn_publication::recovery_requires_exact_agent_and_single_log
}


pub fn context_refresh_reads_only_its_own_unfinished_commands() {
    let operation = Some(ContextOperation { refresh: true, dispatch_fenced: true });
    let before = claimed_context(true, operation, "here", None);
    let skip = claimed_context(false, operation, "here", None);
    let other = claimed_context(true, None, "here", None);
    let good: &[ContextCommand] = &[
        ContextCommand { agent: "there", terminal: false },
        ContextCommand { agent: "here", terminal: true },
    ];
    let bad: &[ContextCommand] = &[
        ContextCommand { agent: "there", terminal: false },
        ContextCommand { agent: "here", terminal: false },
    ];
    proof {
        assert(!context_has_blocker(good, "here")) by {
            assert(forall|i: int| 0 <= i < good.len() ==> !blocks_context(#[trigger] good[i], "here"));
        }
        assert(context_has_blocker(bad, "here")) by {
            assert(blocks_context(bad[1int], "here"));
        }
    }
    let proceed = claimed_context(true, operation, "here", Some(good));
    let refuse = claimed_context(true, operation, "here", Some(bad));
    let ghost exactly = before is ReadCommands && skip is Bind && other is Bind && proceed is Bind && refuse is Conflict;
    assert(exactly); // checks claimed_context_result as claimed_context_result with turn_publication_client::context_refresh_reads_only_its_own_unfinished_commands in turn_publication::context_refresh_reads_only_its_own_unfinished_commands
}


proof fn timeout_replay_and_command_comparison_have_one_answer<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    timeout: Option<RetainedTimeout<'_>>,
    action: &str,
    failed: bool,
    recorded: &'a T,
    expected: &'a T,
    equal: Eq,
    first: TimeoutSettlementStep,
    second: TimeoutSettlementStep,
)
    requires
        timeout_command_one_answer(timeout, action, failed, recorded, expected, equal),
        timeout_settlement_result(timeout, action, failed, recorded, expected, equal, first),
        timeout_settlement_result(timeout, action, failed, recorded, expected, equal, second),
    ensures first == second,
{}

proof fn publication_comparisons_have_one_answer<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: Option<&'a T>,
    observed: Option<&'a T>,
    events: &'a [&'a T],
    logs: &'a [&'a T],
    equal: Eq,
    first: bool,
    second: bool,
)
    ensures
        (publication_record_matches_result(expected, observed, equal, first)
            && publication_record_matches_result(expected, observed, equal, second)) ==> first == second,
        (approval_publication_result(events, logs, equal, first)
            && approval_publication_result(events, logs, equal, second)) ==> first == second,
{}

}
