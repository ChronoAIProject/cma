use cma_runtime::conversation_admission::*;
use vstd::prelude::*;

verus! {

pub fn check_conversation_owner_header(value: Option<u64>, repeated: bool) {
    let missing = conversation_owner_header::<u64>(None, false);
    let one = conversation_owner_header(Some(7u64), false);
    let duplex = conversation_owner_header(Some(7u64), true);
    assert(missing == Ok(None));
    assert(one == Ok(Some(7u64)));
    assert(duplex == Err(())); // checks conversation_owner_header_rule as conversation-owner-header with conversation_admission_client::check_conversation_owner_header in conversation_admission::conversation_owner_header_contract
    let selected = conversation_owner_header(value, repeated);
    assert(selected matches Ok(payload) ==> payload == value);
}

pub fn check_conversation_ack(value: Option<&str>) {
    let requested = conversation_requests_ack(Some("1"));
    let leading_zero = conversation_requests_ack(Some("01"));
    let absent = conversation_requests_ack(None);
    assert(requested && !leading_zero && !absent); // checks conversation_output_ack_rule as conversation-output-ack with conversation_admission_client::check_conversation_ack in conversation_admission::conversation_ack_contract
    let accepted = conversation_requests_ack(value);
    assert(accepted ==> (value matches Some(text) && text@ == "1"@));
}

pub fn check_dormant_conversation(
    query: ConversationAttachment<'_>, retained: DormantConversation<'_>, agent: Option<&str>,
) {
    let original = DormantConversation { boot: "boot", operation: "op", conversation: "thread", agent: "agent" };
    let offered = ConversationAttachment {
        output_ack: Some("1"), challenge: None, boot: Some("boot"), operation: Some("op"),
        conversation: Some("thread"), has_stream: false,
    };
    let matched = dormant_conversation_matches(offered, original, Some("agent"));
    let foreign = dormant_conversation_matches(offered, original, Some("other-agent"));
    let old_boot = dormant_conversation_matches(ConversationAttachment { boot: Some("older"), ..offered }, original, Some("agent"));
    assert(matched && !foreign && !old_boot); // checks dormant_conversation_rule as conversation-dormant with conversation_admission_client::check_dormant_conversation in conversation_admission::dormant_conversation_contract
    let accepted = dormant_conversation_matches(query, retained, agent);
    assert(accepted ==> !query.has_stream && query.challenge is None && (agent matches Some(a) && a@ == retained.agent@));
}

pub fn check_conversation_entry(
    coordinates: (Option<&str>, Option<&str>, Option<u64>), boot: &str, ack: Option<&str>, challenge: bool, stream: bool, retained: bool,
) {
    let bound = conversation_entry((Some("boot"), Some("op"), Some(7u64)), "boot", Some("1"), false, true, true);
    let older = conversation_entry((Some("older"), Some("op"), Some(7u64)), "boot", Some("1"), false, true, true);
    let capacity = conversation_entry::<u64>((None, None, None), "boot", Some("1"), true, false, true);
    let missing = conversation_entry::<u64>((None, None, None), "boot", Some("1"), false, false, true);
    assert((bound matches ConversationEntry::Reattach { operation, conversation } && operation@ == "op"@ && conversation == 7) && older is Refuse && capacity is WithoutAttachment && missing is Refuse); // checks conversation_entry_rule as conversation-entry with conversation_admission_client::check_conversation_entry in conversation_admission::conversation_entry_contract
    let entry = conversation_entry(coordinates, boot, ack, challenge, stream, retained);
    assert(entry is Reattach ==> !challenge && coordinates.0 is Some && coordinates.0->Some_0@ == boot@);
    assert(entry is WithoutAttachment ==> !stream && coordinates.0 is None && coordinates.1 is None && coordinates.2 is None);
}

pub fn check_conversation_stream_anchor(acknowledged: u64) {
    let empty = conversation_stream_anchor(false, 0);
    let ambiguous = conversation_stream_anchor(false, 1);
    let explicit = conversation_stream_anchor(true, 1);
    assert(empty && !ambiguous && explicit); // checks conversation_stream_anchor_rule as conversation-stream-anchor with conversation_admission_client::check_conversation_stream_anchor in conversation_admission::conversation_stream_anchor_contract
    let allowed = conversation_stream_anchor(false, acknowledged);
    assert(allowed ==> acknowledged == 0);
}

pub fn check_conversation_cursor(value: Option<u64>) {
    let absent = conversation_initial_cursor(None);
    let returned = conversation_initial_cursor(Some(7));
    assert(absent == 0 && returned == 7); // checks conversation_initial_cursor_rule as conversation-initial-cursor with conversation_admission_client::check_conversation_cursor in conversation_admission::conversation_cursor_contract
    let cursor = conversation_initial_cursor(value);
    assert(value matches Some(previous) ==> cursor == previous);
}

pub fn check_conversation_input(lane: u8, acknowledge: bool) {
    let ack = conversation_input_lane(5, true, 5, 2);
    let legacy = conversation_input_lane(5, false, 5, 2);
    let agent = conversation_input_lane(2, false, 5, 2);
    assert(ack is Acknowledge && legacy == ConversationInput::Unsupported(5) && agent is Agent); // checks conversation_input_lane_rule as conversation-input-lane with conversation_admission_client::check_conversation_input in conversation_admission::conversation_input_contract
    let selected = conversation_input_lane(lane, acknowledge, 5, 2);
    assert(selected is Acknowledge ==> lane == 5 && acknowledge);
}

pub fn check_conversation_gap(skipped: u64) {
    let normal = conversation_gap_count(7);
    let huge = conversation_gap_count(u64::MAX);
    assert(normal == 7 && huge == usize::MAX); // checks conversation_gap_count_rule as conversation-gap-count with conversation_admission_client::check_conversation_gap in conversation_admission::conversation_gap_contract
    let frames = conversation_gap_count(skipped);
    assert(frames as int <= skipped as int);
}

pub fn check_conversation_output(acknowledge: bool) {
    let durable = conversation_output_mode(true);
    let legacy = conversation_output_mode(false);
    assert(durable is Acknowledged && legacy is Legacy); // checks conversation_output_mode_rule as conversation-output-mode with conversation_admission_client::check_conversation_output in conversation_admission::conversation_output_contract
    let mode = conversation_output_mode(acknowledge);
    assert(mode is Legacy ==> !acknowledge);
}

pub fn check_conversation_send(has_owner: bool) {
    let owned = conversation_send_mode(true);
    let legacy = conversation_send_mode(false);
    assert(owned is Bounded && legacy is Direct); // checks conversation_send_mode_rule as conversation-send-mode with conversation_admission_client::check_conversation_send in conversation_admission::conversation_send_contract
    let mode = conversation_send_mode(has_owner);
    assert(mode is Direct ==> !has_owner);
}


pub fn check_reattachment(observed: Result<(u64, u64), u64>, stream: bool) {
    let fresh = conversation_reattachment::<u64, u64>(Ok((7, 0)), false);
    let resumed = conversation_reattachment::<u64, u64>(Ok((9, 1)), true);
    let ambiguous = conversation_reattachment::<u64, u64>(Ok((9, 1)), false);
    let corrupt = conversation_reattachment::<u64, u64>(Err(12), true);
    assert((fresh matches ConversationReattachment::Attach(value) && value == 7) && (resumed matches ConversationReattachment::Attach(value) && value == 9) && ambiguous is StreamRequired && (corrupt matches ConversationReattachment::Refuse(reason) && reason == 12)); // checks conversation_reattachment_rule as conversation-reattachment with conversation_admission_client::check_reattachment in conversation_admission::conversation_reattachment_contract
    let step = conversation_reattachment(observed, stream);
    assert(step is StreamRequired ==> !stream);
}

pub fn check_snapshot(observed: Result<u64, usize>) {
    let frame = conversation_snapshot::<u64>(Ok(7));
    let gap = conversation_snapshot::<u64>(Err(17));
    assert((frame matches ConversationSnapshot::Replay(snapshot) && snapshot == 7) && (gap matches ConversationSnapshot::SendGapAndClose(frames) && frames == 17)); // checks conversation_snapshot_rule as conversation-snapshot with conversation_admission_client::check_snapshot in conversation_admission::conversation_snapshot_contract
    let plan = conversation_snapshot(observed);
    assert(plan matches ConversationSnapshot::SendGapAndClose(frames) ==> observed matches Err(missed) && missed == frames);
}

pub fn check_broadcast(observed: ConversationBroadcast<u64>) {
    let frame = conversation_broadcast(ConversationBroadcast::Received(7u64));
    let gap = conversation_broadcast::<u64>(ConversationBroadcast::Lagged(17));
    let closed = conversation_broadcast::<u64>(ConversationBroadcast::Closed);
    assert((frame matches ConversationBroadcastStep::Send(value) && value == 7) && (gap matches ConversationBroadcastStep::SendGap(frames) && frames == 17) && closed is Close); // checks conversation_broadcast_rule as conversation-broadcast with conversation_admission_client::check_broadcast in conversation_admission::conversation_broadcast_contract
    let plan = conversation_broadcast(observed);
    assert(plan is Close ==> observed is Closed);
}

pub fn check_send_deadline(remaining: Option<Option<u128>>, maximum: u128) {
    let legacy = conversation_send_deadline(None, 20);
    let expired = conversation_send_deadline(Some(None), 20);
    let earlier = conversation_send_deadline(Some(Some(19)), 20);
    let equal = conversation_send_deadline(Some(Some(20)), 20);
    let later = conversation_send_deadline(Some(Some(21)), 20);
    assert(legacy is SendLimit && expired is Owner && earlier is Owner && equal is SendLimit && later is SendLimit); // checks conversation_send_deadline_rule as conversation-send-deadline with conversation_admission_client::check_send_deadline in conversation_admission::conversation_send_deadline_contract
    let selected = conversation_send_deadline(remaining, maximum);
    assert(selected is Owner ==> remaining is Some);
}

pub fn check_send_completed(result: Result<Result<(), ()>, ()>) {
    let sent = conversation_send_completed(Ok(Ok(())));
    let refused = conversation_send_completed(Ok(Err(())));
    let timed_out = conversation_send_completed(Err(()));
    assert(sent && !refused && !timed_out); // checks conversation_send_completed_rule as conversation-send-completed with conversation_admission_client::check_send_completed in conversation_admission::conversation_send_completed_contract
    let sent = conversation_send_completed(result);
    assert(sent ==> (result matches Ok(sink) && sink is Ok));
}
}
