use maintenance_producer::input_rule::{
    active_control_handoff, can_reuse_recording, closed_input_recorder_nonce,
    control_command_eligible, initial_control_attachment_matches, retained_control_progress,
    retained_input_action, retained_repeat_open, scoped_owner_applies, usable_input,
    ControlApprovalLocator, ControlHandoffKind, InputObservation, InputOwner, InputRequest,
    InputStatus, RetainedInputRead,
};
use vstd::prelude::*;

verus! {
fn only_closed_sender_returns_the_observed_nonce(status: InputStatus, observed: Option<u64>) {
    let closed = closed_input_recorder_nonce(InputStatus::SenderClosed, Some(u64::MAX));
    assert(closed == Some(u64::MAX));
    let absent = closed_input_recorder_nonce(InputStatus::SenderClosed, None);
    let nonce = closed_input_recorder_nonce(status, observed);
    assert(status is SenderClosed && observed is Some ==> nonce == observed);
    assert(absent is None && (!(status is SenderClosed) ==> nonce is None)); // checks closed_input_recorder_nonce_rule with only_closed_sender_returns_the_observed_nonce in sandbox::live_agents::capacity::tests::only_a_closed_sender_exposes_its_recorder_nonce
}

fn exact_attachment(
    published: bool,
    owner_current: bool,
    recorder_running: bool,
    sender_open: bool,
) {
    let request = InputRequest {
        conversation: "conversation", generation: 4,
        owner: Some(InputOwner { agent: "agent", instance: "manager", epoch: 5, protocol: 3 }),
        fence: Some(9),
    };
    let observed = InputObservation {
        conversation: "conversation", generation: 4,
        owner: Some(InputOwner { agent: "agent", instance: "manager", epoch: 5, protocol: 3 }),
        owner_current: Some(owner_current), published, recorder_running, sender_open,
        fence: 9, watermark: Some((4, 9, false)),
    };
    let status = usable_input(&request, &observed);
    assert((status is Usable) <==> (published && owner_current && recorder_running && sender_open)); // checks usable_input_rule with exact_attachment in sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
}

fn capacity_replacement_cannot_cross_a_newer_watermark() {
    let request = InputRequest { conversation: "conversation", generation: 4, owner: None, fence: Some(9) };
    let observed = InputObservation {
        conversation: "conversation", generation: 4, owner: None, owner_current: Some(true),
        published: true, recorder_running: true, sender_open: false, fence: 7,
        watermark: Some((4, 7, false)),
    };
    let eligible = usable_input(&request, &observed);
    let newer = InputObservation { watermark: Some((4, 10, false)), ..observed };
    let refused = usable_input(&request, &newer);
    let fenced = InputObservation { watermark: Some((4, 9, true)), ..newer };
    let retired = usable_input(&request, &fenced);
    assert(eligible is ClosedAtOlderFence && refused is ClosedAtWrongFence && retired is ClosedAtWrongFence);
}

fn refuses_previous_owner_and_wrong_generation() {
    let old_owner = usable_input(
        &InputRequest {
            conversation: "conversation", generation: 4,
            owner: Some(InputOwner { agent: "agent", instance: "manager", epoch: 6, protocol: 3 }),
            fence: None,
        },
        &InputObservation {
            conversation: "conversation", generation: 4,
            owner: Some(InputOwner { agent: "agent", instance: "manager", epoch: 5, protocol: 3 }),
            owner_current: None, published: true, recorder_running: true, sender_open: true,
            fence: 9, watermark: None,
        },
    );
    let old_generation = usable_input(
        &InputRequest { conversation: "conversation", generation: 5, owner: None, fence: None },
        &InputObservation {
            conversation: "conversation", generation: 4, owner: None,
            owner_current: None, published: true, recorder_running: true, sender_open: true,
            fence: 9, watermark: None,
        },
    );
    assert(old_owner is WrongOwner && old_generation is WrongGeneration);
}

fn exact_target_requests_a_live_owner_observation() {
    let ready = usable_input(
        &InputRequest { conversation: "conversation", generation: 4, owner: None, fence: None },
        &InputObservation {
            conversation: "conversation", generation: 4, owner: None,
            owner_current: None, published: true, recorder_running: true, sender_open: true,
            fence: 9, watermark: None,
        },
    );
    assert(ready is CheckOwner);
}

fn preserves_active_output_across_durable_read() {
    let reusable = retained_input_action(InputStatus::Usable, Some(11), RetainedInputRead::Snapshot(None), Some(9), None);
    let active = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9), None);
    let late_close = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(None), None, None);
    let replaced = retained_input_action(InputStatus::SenderClosed, Some(12), RetainedInputRead::Snapshot(Some(11)), None, None);
    let idle = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(Some(11)), None, None);
    let ended = retained_input_action(InputStatus::RecorderEnded, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9), None);
    let older_recording = retained_input_action(InputStatus::ClosedAtWrongFence, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9), None);
    let native_active = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::NativeProof, Some(9), None);
    let native_idle = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::NativeProof, None, None);
    let control = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9), Some(9));
    let foreign_control = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9), Some(8));
    let newer_capacity = retained_input_action(InputStatus::ClosedAtOlderFence, Some(11), RetainedInputRead::NativeProof, Some(9), None);
    let newer_snapshot = retained_input_action(InputStatus::ClosedAtOlderFence, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9), None);
    assert(reusable is Reuse && active is KeepRecording && late_close is KeepRecording && replaced is KeepRecording && idle is Replace && ended is Replace && older_recording is KeepRecording && native_active is KeepRecording && native_idle is Replace && control is Replace && foreign_control is KeepRecording && newer_capacity is Replace && newer_snapshot is KeepRecording); // checks retained_input_action_rule with preserves_active_output_across_durable_read in sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
}

fn same_fence_needs_a_live_writer_and_recorder() {
    let healthy = can_reuse_recording(true, true, true, true);
    let dead_writer = can_reuse_recording(true, true, true, false);
    let dead_recorder = can_reuse_recording(true, true, false, true);
    let fresh = can_reuse_recording(false, true, true, true);
    let foreign = can_reuse_recording(true, false, true, true);
    assert(healthy && !dead_writer && !dead_recorder && !fresh && !foreign); // checks reuse_recording_rule with same_fence_needs_a_live_writer_and_recorder in sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
}

fn exact_repair(conversation: &str, generation: u64, fence: u64, epoch: u64) -> (request: InputRequest<'_>)
    ensures request.conversation@ =~= conversation@,
        request.generation == generation, request.fence == Some(fence),
        request.owner is Some, request.owner->Some_0.epoch == epoch,
        request.owner->Some_0.agent@ =~= "agent"@, request.owner->Some_0.instance@ =~= "manager"@,
        request.owner->Some_0.protocol == 3,
{
    InputRequest {
        conversation, generation, fence: Some(fence),
        owner: Some(InputOwner { agent: "agent", instance: "manager", epoch, protocol: 3 }),
    }
}

fn repeat_wait_ends_at_five_seconds() {
    let prior = exact_repair("conversation", 4, 8, 5);
    let start = retained_repeat_open(exact_repair("conversation", 4, 8, 5), prior, 0, None);
    let last = retained_repeat_open(exact_repair("conversation", 4, 8, 5), exact_repair("conversation", 4, 8, 5), 4999, None);
    let end = retained_repeat_open(exact_repair("conversation", 4, 8, 5), exact_repair("conversation", 4, 8, 5), 5000, None);
    let different_owner = retained_repeat_open(exact_repair("conversation", 4, 8, 6), exact_repair("conversation", 4, 8, 5), 0, None);
    let different_fence = retained_repeat_open(exact_repair("conversation", 4, 9, 5), exact_repair("conversation", 4, 8, 5), 0, None);
    let active = retained_repeat_open(exact_repair("conversation", 4, 8, 5), exact_repair("conversation", 4, 8, 5), 0, Some(7));
    assert(start == Some(5000u64) && last == Some(1u64) && end is None && different_owner is None && different_fence is None && active is None); // checks retained_repeat_open_rule with repeat_wait_ends_at_five_seconds in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_keeps_active_output_and_reconnects_for_the_waiting_message
}

fn active_control_needs_the_exact_prompt_and_pending_locator() {
    let stop = active_control_handoff(7, Some(7), "c", "c", 4, false, ControlHandoffKind::Interrupt);
    let stale_stop = active_control_handoff(7, Some(6), "c", "c", 4, false, ControlHandoffKind::Interrupt);
    let wrong_stream = active_control_handoff(7, Some(7), "c", "d", 4, false, ControlHandoffKind::Interrupt);
    let answer = active_control_handoff(7, Some(7), "c", "c", 4, true, ControlHandoffKind::Answer { approval_id: "p", pending: Some(ControlApprovalLocator { approval_id: "p", session: "c", digest: "p", version: 1, expected_version: 1, call_valid: true }) });
    let foreign = active_control_handoff(7, Some(7), "c", "c", 4, true, ControlHandoffKind::Answer { approval_id: "p", pending: Some(ControlApprovalLocator { approval_id: "p", session: "d", digest: "p", version: 1, expected_version: 1, call_valid: true }) });
    let missing = active_control_handoff(7, Some(7), "c", "c", 4, true, ControlHandoffKind::Answer { approval_id: "p", pending: None });
    let uncommitted = active_control_handoff(7, Some(7), "c", "c", 0, true, ControlHandoffKind::Interrupt);
    let wrong_version = active_control_handoff(7, Some(7), "c", "c", 4, true, ControlHandoffKind::Answer { approval_id: "p", pending: Some(ControlApprovalLocator { approval_id: "p", session: "c", digest: "p", version: 2, expected_version: 1, call_valid: true }) });
    let invalid_call = active_control_handoff(7, Some(7), "c", "c", 4, true, ControlHandoffKind::Answer { approval_id: "p", pending: Some(ControlApprovalLocator { approval_id: "p", session: "c", digest: "p", version: 1, expected_version: 1, call_valid: false }) });
    assert(stop && !stale_stop && !wrong_stream && answer && !foreign && !missing && uncommitted && !wrong_version && !invalid_call); // checks active_control_handoff_rule with active_control_needs_the_exact_prompt_and_pending_locator in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
}
fn a_foreign_scope_never_replaces_the_target_owner_check() {
    let same = scoped_owner_applies("agent-a", "agent-a");
    let foreign = scoped_owner_applies("agent-b", "agent-a");
    assert(same && !foreign); // checks scoped_owner_rule with a_foreign_scope_never_replaces_the_target_owner_check in sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
}

fn queued_control_has_exact_owner_and_no_dispatch() {
    let ready = control_command_eligible("agent", "agent", "owner", Some("owner"), true, false, false);
    let other_agent = control_command_eligible("agent", "other", "owner", Some("owner"), true, false, false);
    let other_owner = control_command_eligible("agent", "agent", "owner", Some("other"), true, false, false);
    let dispatched = control_command_eligible("agent", "agent", "owner", Some("owner"), true, true, false);
    let expired = control_command_eligible("agent", "agent", "owner", Some("owner"), true, false, true);
    let finished = control_command_eligible("agent", "agent", "owner", Some("owner"), false, false, false);
    assert(ready && !other_agent && !other_owner && !dispatched && !expired && !finished); // checks control_command_eligibility_rule with queued_control_has_exact_owner_and_no_dispatch in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
}

fn only_the_same_control_can_advance_its_output_position() {
    let start = (Some("journal"), 4, Some("a"));
    let later = (Some("journal"), 5, Some("b"));
    let approval = Some(("approval", "locator"));
    let advance = retained_control_progress(7, 7, "command", "command", approval, approval, start, later);
    let rewind = retained_control_progress(7, 7, "command", "command", approval, approval, later, start);
    let changed = retained_control_progress(7, 7, "command", "command", approval, Some(("approval", "other")), start, later);
    let other_journal = retained_control_progress(7, 7, "command", "command", approval, approval, start, (Some("foreign"), 5, Some("b")));
    assert(advance && !rewind && !changed && !other_journal); // checks retained_control_progress_rule with only_the_same_control_can_advance_its_output_position in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
}

fn empty_journal_needs_the_exact_retained_attachment() {
    let exact = initial_control_attachment_matches(Some(4), 4, "conversation", "conversation");
    let foreign = initial_control_attachment_matches(Some(4), 4, "conversation", "other");
    let wrong_generation = initial_control_attachment_matches(Some(3), 4, "conversation", "conversation");
    let absent = initial_control_attachment_matches(None, 4, "conversation", "conversation");
    assert(exact && !foreign && !wrong_generation && !absent); // checks initial_control_attachment_rule with empty_journal_needs_the_exact_retained_attachment in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
}
}
