use cma_conversation_service::relay_live_policy::{
    live_follow_interrupt, live_owner_is_local, live_retirement_exit, live_retirement_notice, LiveExit,
    live_frame_room, live_lag_shape, live_retirement_shape, live_peer_chunk, LivePeerChunk,
    live_control_query, live_fragment_allowed, live_observation_scope, live_peer_reply,
    live_read_scope, LivePeerReply, LiveReadScope,
    live_admission_reply, live_frame_delimiter, live_local_delivery, live_peer_open, live_renewal_deadline,
    LiveLaneAction, LiveLaneObservation, LivePeerOpen,
};
use vstd::prelude::*;

verus! {

pub fn check_live_read_scope(expected: &str) {
    proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
    let new_permit = live_read_scope(expected, None);
    let same = live_read_scope(expected, Some(expected));
    let foreign = live_read_scope("agent-a", Some("agent-b"));
    assert(new_permit is AcquireObserver && same is CheckObservation && foreign is Refuse); // checks live_read_scope_rule with relay_live_policy_client::check_live_read_scope in relay_live_policy::keeps_exact_agent_admission_and_observation
}

pub fn check_live_observation_scope(expected: &str) {
    proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
    let absent = live_observation_scope(expected, None);
    let same = live_observation_scope(expected, Some(expected));
    let foreign = live_observation_scope("agent-a", Some("agent-b"));
    assert(!absent && same && !foreign); // checks live_observation_scope_rule with relay_live_policy_client::check_live_observation_scope in relay_live_policy::keeps_exact_agent_admission_and_observation
}

pub fn check_live_peer_reply(status: u16) {
    let accepted = live_peer_reply(299);
    let capacity = live_peer_reply(429);
    let unavailable = live_peer_reply(300);
    let observed = live_peer_reply(status);
    assert((accepted is Accepted && capacity is Capacity && unavailable is Unavailable) && ((observed == LivePeerReply::Accepted) <==> 200 <= status < 300)); // checks live_peer_reply_rule with relay_live_policy_client::check_live_peer_reply in relay_live_policy::retains_2xx_capacity_and_other_refusals
}

pub fn check_live_control_query(query: Option<&str>) {
    proof { reveal_strlit("live_control=1"); reveal_strlit("live_control=0"); }
    let controls = live_control_query(Some("live_control=1"));
    let refused = live_control_query(Some("live_control=0"));
    let observed = live_control_query(query);
    assert((controls && !refused) && (observed <==> (query matches Some(text) && text@ == "live_control=1"@))); // checks live_control_query_rule with relay_live_policy_client::check_live_control_query in relay_live_policy::requires_the_exact_control_query
}

pub fn check_live_fragment_allowed(owner: &str) {
    proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
    let full = live_fragment_allowed(owner, owner, 16384);
    let oversized = live_fragment_allowed(owner, owner, 16385);
    let foreign = live_fragment_allowed("agent-a", "agent-b", 0);
    assert(full && !oversized && !foreign); // checks live_fragment_allowed_rule with relay_live_policy_client::check_live_fragment_allowed in relay_live_policy::requires_exact_fragment_agent_and_16_kib_limit
}

pub fn check_live_frame_room(bytes: usize, limit: usize) {
    let last = live_frame_room(131071, 131072);
    let full = live_frame_room(131072, 131072);
    let room = live_frame_room(bytes, limit);
    assert((last && !full) && (room <==> bytes < limit)); // checks live_frame_room_rule with relay_live_policy_client::check_live_frame_room in relay_live_policy::reserves_one_delimiter_byte
}

pub fn check_live_retirement_shape() {
    let terminal = live_retirement_shape(false, false, 2, 3);
    let before_end = live_retirement_shape(false, false, 1, 3);
    let data = live_retirement_shape(true, false, 2, 3);
    assert(terminal && !before_end && !data); // checks live_retirement_shape_rule with relay_live_policy_client::check_live_retirement_shape in relay_live_policy::keeps_retirement_terminal_and_dataless
}

pub fn check_live_lag_shape() {
    let lag = live_lag_shape(false, false, 1);
    let empty = live_lag_shape(false, false, 0);
    let mixed = live_lag_shape(false, true, 1);
    assert(lag && !empty && !mixed); // checks live_lag_shape_rule with relay_live_policy_client::check_live_lag_shape in relay_live_policy::requires_positive_lag_without_ordinary_data
}

pub fn check_live_peer_chunk(original: u64) {
    let data = live_peer_chunk::<u64, (), ()>(Ok(Some(Ok(original))), true);
    let closed = live_peer_chunk::<u64, (), ()>(Ok(None), false);
    let partial = live_peer_chunk::<u64, (), ()>(Ok(None), true);
    let timed_out = live_peer_chunk::<u64, (), ()>(Err(()), false);
    let transport = live_peer_chunk::<u64, (), ()>(Ok(Some(Err(()))), false);
    assert(data == LivePeerChunk::Data(original) && closed is End && partial is PartialFrame && timed_out is Timeout && transport is Transport); // checks live_peer_chunk_rule with relay_live_policy_client::check_live_peer_chunk in relay_live_policy::keeps_original_chunk_and_exact_receive_exit
}

pub fn check_live_owner_is_local(owner: &str) {
    proof { reveal_strlit("instance-a"); reveal_strlit("instance-b"); }
    let local = live_owner_is_local(owner, owner);
    let remote = live_owner_is_local("instance-a", "instance-b");
    assert(local && !remote); // checks live_owner_is_local_rule with relay_live_policy_client::check_live_owner_is_local in relay_live_policy::keeps_the_exact_local_instance
}

pub fn check_live_retirement_exit() {
    let clean = live_retirement_exit(true);
    let buffered = live_retirement_exit(false);
    assert(clean is CleanRetirement && buffered is BufferedRetirement); // checks live_retirement_exit_rule with relay_live_policy_client::check_live_retirement_exit in relay_live_policy::requires_clean_retirement_for_interruption_and_control
}

pub fn check_live_follow_interrupt(exit: LiveExit) {
    let clean = live_follow_interrupt(LiveExit::CleanRetirement);
    let buffered = live_follow_interrupt(LiveExit::BufferedRetirement);
    let actual = live_follow_interrupt(exit);
    assert((clean && !buffered) && (actual <==> exit is CleanRetirement)); // checks live_follow_interrupt_rule with relay_live_policy_client::check_live_follow_interrupt in relay_live_policy::requires_clean_retirement_for_interruption_and_control
}

pub fn check_live_retirement_notice() {
    let ready = live_retirement_notice(true, LiveExit::CleanRetirement);
    let disabled = live_retirement_notice(false, LiveExit::CleanRetirement);
    let buffered = live_retirement_notice(true, LiveExit::BufferedRetirement);
    assert(ready && !disabled && !buffered); // checks live_retirement_notice_rule with relay_live_policy_client::check_live_retirement_notice in relay_live_policy::requires_clean_retirement_for_interruption_and_control
}

pub fn check_live_admission_reply(original: u64, answer: u8) {
    let sent = live_admission_reply(Some(original), answer);
    let missing = live_admission_reply(None::<u64>, answer);
    assert(sent == Some((original, answer)) && missing is None); // checks live_admission_reply_rule with relay_live_policy_client::check_live_admission_reply in relay_live_policy::keeps_the_original_sender_and_reply
}

pub fn check_live_local_delivery(original: u64, count: u64) {
    let item = live_local_delivery(LiveLaneObservation::Current(original), false);
    let gap = live_local_delivery::<u64>(LiveLaneObservation::Stale, true);
    let lag = live_local_delivery::<u64>(LiveLaneObservation::Lagged(count), true);
    let silent_gap = live_local_delivery::<u64>(LiveLaneObservation::Stale, false);
    let silent_lag = live_local_delivery::<u64>(LiveLaneObservation::Lagged(count), false);
    let closed = live_local_delivery::<u64>(LiveLaneObservation::Closed, true);
    assert(item == LiveLaneAction::Publish(original) && gap is Gap && lag == LiveLaneAction::Lagged(count) && silent_gap is Stop && silent_lag is Stop && closed is Stop); // checks live_local_delivery_rule with relay_live_policy_client::check_live_local_delivery in relay_live_policy::keeps_current_delivery_and_gates_loss_controls
}

pub fn check_live_renewal_deadline(original: u64) {
    let renewal = live_renewal_deadline(Some(original), true);
    let unavailable = live_renewal_deadline(Some(original), false);
    let missing = live_renewal_deadline(None::<u64>, true);
    assert(renewal == Some(original) && unavailable is None && missing is None); // checks live_renewal_deadline_rule with relay_live_policy_client::check_live_renewal_deadline in relay_live_policy::only_ready_observed_deadlines_renew
}

pub fn check_live_frame_delimiter(byte: u8) {
    let line_feed = live_frame_delimiter(10);
    let carriage_return = live_frame_delimiter(13);
    let observed = live_frame_delimiter(byte);
    assert((line_feed && !carriage_return) && (observed <==> byte == 10)); // checks live_frame_delimiter_rule with relay_live_policy_client::check_live_frame_delimiter in relay_live_policy::accepts_only_line_feed_as_a_frame_delimiter
}

pub fn check_live_peer_open(original: u64) {
    let response = live_peer_open::<_, (), ()>(Ok(Ok(original)));
    let transport = live_peer_open::<u64, (), ()>(Ok(Err(())));
    let timeout = live_peer_open::<u64, (), ()>(Err(()));
    assert(response == LivePeerOpen::Response(original) && transport is Transport && timeout is Timeout); // checks live_peer_open_rule with relay_live_policy_client::check_live_peer_open in relay_live_policy::keeps_open_response_transport_and_timeout_distinct
}

}
