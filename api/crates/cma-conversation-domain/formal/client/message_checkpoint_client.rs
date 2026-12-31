use cma_conversation_domain::message_checkpoint::{
    appended_row_valid, checkpoint_advance, checkpoint_current, checkpoint_in_turn, checkpoint_reanchors, checkpoint_recovery,
    checkpoint_shape_valid, reconnection_row, same_conversation, same_number, CheckpointAdvance, CheckpointAnchor, CheckpointRecovery,
    CheckpointShape, ConversationPosition,
};

verus! {

pub fn check_same_conversation() {
    let same = same_conversation(Some("c"), Some("c"));
    let neither = same_conversation(None, None);
    let one = same_conversation(Some("c"), None);
    assert(same && neither && !one); // checks same_conversation_rule with check_same_conversation in message_checkpoint::a_checkpoint_is_restored_only_for_its_own_turn
}

pub fn check_same_number() {
    let same = same_number(Some(4), Some(4));
    let other = same_number(Some(4), Some(5));
    let one = same_number(None, Some(4));
    assert(same && !other && !one); // checks same_number_rule with check_same_number in message_checkpoint::a_checkpoint_is_restored_only_for_its_own_turn
}

pub fn check_checkpoint_in_turn() {
    let anchor = CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: Some(7), after_sequence: 9, empty: false, text_published: true };
    let same = checkpoint_in_turn(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 12 });
    let other = checkpoint_in_turn(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(8), last_sequence: 9 });
    assert(same && !other); // checks checkpoint_in_turn_rule with check_checkpoint_in_turn in message_checkpoint::a_checkpoint_is_restored_only_for_its_own_turn
}

pub fn check_checkpoint_current() {
    let anchor = CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: Some(7), after_sequence: 9, empty: false, text_published: true };
    let same = checkpoint_current(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 9 });
    let later = checkpoint_current(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 10 });
    assert(same && !later); // checks checkpoint_current_rule with check_checkpoint_current in message_checkpoint::a_checkpoint_is_restored_only_for_its_own_turn
}

pub fn check_checkpoint_reanchors() {
    let agent = ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 12 };
    let held = checkpoint_reanchors(CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: Some(7), after_sequence: 9, empty: false, text_published: true }, agent);
    let empty = checkpoint_reanchors(CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: Some(7), after_sequence: 9, empty: true, text_published: false }, agent);
    let current = checkpoint_reanchors(CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: Some(7), after_sequence: 12, empty: false, text_published: true }, agent);
    assert(held && !empty && !current); // checks checkpoint_reanchors_rule with check_checkpoint_reanchors in message_checkpoint::a_held_message_moves_only_to_a_later_row_of_its_turn
}

pub fn check_checkpoint_recovery() {
    let anchor = CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: Some(7), after_sequence: 9, empty: false, text_published: true };
    let restored = checkpoint_recovery(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 9 }, 200);
    let checked = checkpoint_recovery(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 209 }, 200);
    let stale = checkpoint_recovery(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 210 }, 200);
    let moved = checkpoint_recovery(anchor, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(10), last_sequence: 10 }, 200);
    assert(restored is Restore && checked == CheckpointRecovery::CheckRows(200) && stale is Stale && moved is StartEmpty); // checks checkpoint_recovery_rule with check_checkpoint_recovery in message_checkpoint::a_checkpoint_is_restored_only_for_its_own_turn
}

pub fn check_reconnection_row() {
    let next = reconnection_row(9, 1, true, 11, true);
    let gap = reconnection_row(9, 1, true, 12, true);
    let other = reconnection_row(9, 1, true, 11, false);
    assert(next && !gap && !other); // checks reconnection_row_rule with check_reconnection_row in message_checkpoint::only_connection_rows_may_follow_a_held_message
}

pub fn check_checkpoint_advance() {
    let held = CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: Some(7), after_sequence: 9, empty: false, text_published: true };
    let idle = CheckpointAnchor { conversation_id: "c", runtime_generation: 2, active_turn: None, after_sequence: 9, empty: true, text_published: false };
    let working = ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 9 };
    let resting = ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: None, last_sequence: 9 };
    let earlier = ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(1), active_turn: None, last_sequence: 8 };
    let followed = checkpoint_advance(held, working, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(7), last_sequence: 11 });
    let renewed = checkpoint_advance(held, working, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(3), active_turn: Some(7), last_sequence: 11 });
    let started = checkpoint_advance(idle, resting, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: Some(10), last_sequence: 11 });
    let adopted = checkpoint_advance(idle, earlier, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: None, last_sequence: 11 });
    let ended = checkpoint_advance(held, working, ConversationPosition { conversation_id: Some("c"), runtime_generation: Some(2), active_turn: None, last_sequence: 11 });
    let foreign = checkpoint_advance(idle, working, working);
    let ghost carried = followed is Follow && started is Follow && adopted is Follow
        && renewed == (CheckpointAdvance::Reconnect { runtime_generation: 3, after_sequence: 11 });
    assert(carried && ended == (CheckpointAdvance::DropMessage { keep_output: true }) && foreign is Keep); // checks checkpoint_advance_rule with check_checkpoint_advance in message_checkpoint::an_update_carries_a_checkpoint_only_within_its_conversation
}

pub fn check_checkpoint_shape_valid() {
    let held = checkpoint_shape_valid(CheckpointShape { version: 1, update_id_valid: true, fingerprint_valid: true, conversation_id_bytes: 4096,
        runtime_generation: 1, active_turn: Some(7), message_bytes: 100, text_published: true, message_id_bytes: Some(4096), working_state: false, appended_rows: 64 }, 100, 64);
    let long = checkpoint_shape_valid(CheckpointShape { version: 1, update_id_valid: true, fingerprint_valid: true, conversation_id_bytes: 4096,
        runtime_generation: 1, active_turn: Some(7), message_bytes: 101, text_published: true, message_id_bytes: None, working_state: false, appended_rows: 64 }, 100, 64);
    let idle = checkpoint_shape_valid(CheckpointShape { version: 1, update_id_valid: true, fingerprint_valid: true, conversation_id_bytes: 4096,
        runtime_generation: 1, active_turn: None, message_bytes: 1, text_published: true, message_id_bytes: None, working_state: false, appended_rows: 0 }, 100, 64);
    assert(held && !long && !idle); // checks checkpoint_shape_valid_rule with check_checkpoint_shape_valid in message_checkpoint::a_stored_checkpoint_keeps_its_limits
}

pub fn check_appended_row_valid() {
    let first = appended_row_valid(None, 4, 9);
    let next = appended_row_valid(Some(8), 9, 9);
    let beyond = appended_row_valid(Some(9), 10, 9);
    let gap = appended_row_valid(Some(6), 8, 9);
    assert(first && next && !beyond && !gap); // checks appended_row_valid_rule with check_appended_row_valid in message_checkpoint::a_stored_checkpoint_keeps_its_limits
}

}
