use maintenance_producer::input_rule::{
    can_reuse_recording, retained_input_action, retained_repeat_open, usable_input, InputObservation, InputOwner, InputRequest, InputStatus, RetainedInputRead,
};
use vstd::prelude::*;

verus! {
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
    let reusable = retained_input_action(InputStatus::Usable, Some(11), RetainedInputRead::Snapshot(None), Some(9));
    let active = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9));
    let late_close = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(None), None);
    let replaced = retained_input_action(InputStatus::SenderClosed, Some(12), RetainedInputRead::Snapshot(Some(11)), None);
    let idle = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::Snapshot(Some(11)), None);
    let ended = retained_input_action(InputStatus::RecorderEnded, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9));
    let older_recording = retained_input_action(InputStatus::ClosedAtWrongFence, Some(11), RetainedInputRead::Snapshot(Some(11)), Some(9));
    let native_active = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::NativeProof, Some(9));
    let native_idle = retained_input_action(InputStatus::SenderClosed, Some(11), RetainedInputRead::NativeProof, None);
    assert(reusable is Reuse && active is KeepRecording && late_close is KeepRecording && replaced is KeepRecording && idle is Replace && ended is Replace && older_recording is KeepRecording && native_active is KeepRecording && native_idle is Replace); // checks retained_input_action_rule with preserves_active_output_across_durable_read in sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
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
}
