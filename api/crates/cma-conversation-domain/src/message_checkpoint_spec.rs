verus! {

/// The conversation that an optional identity names, as text.
pub open spec fn named(id: Option<&str>) -> Option<Seq<char>> {
    if id is Some { Some(id->0@) } else { None }
}

pub open spec fn same_conversation_rule(left: Option<&str>, right: Option<&str>, same: bool) -> bool {
    same <==> named(left) == named(right)
}

pub open spec fn same_number_rule(left: Option<u64>, right: Option<u64>, same: bool) -> bool {
    same <==> left == right
}

pub open spec fn checkpoint_in_turn_rule(anchor: CheckpointAnchor<'_>, agent: ConversationPosition<'_>, within: bool) -> bool {
    within <==> named(agent.conversation_id) == Some(anchor.conversation_id@)
        && agent.runtime_generation == Some(anchor.runtime_generation) && agent.active_turn == anchor.active_turn
}

pub open spec fn checkpoint_current_rule(anchor: CheckpointAnchor<'_>, agent: ConversationPosition<'_>, current: bool) -> bool {
    current <==> checkpoint_in_turn_rule(anchor, agent, true) && anchor.after_sequence == agent.last_sequence
}

pub open spec fn checkpoint_reanchors_rule(anchor: CheckpointAnchor<'_>, agent: ConversationPosition<'_>, moves: bool) -> bool {
    moves <==> !anchor.empty && anchor.after_sequence < agent.last_sequence && checkpoint_in_turn_rule(anchor, agent, true)
}

pub open spec fn checkpoint_recovery_rule(
    anchor: CheckpointAnchor<'_>, agent: ConversationPosition<'_>, page: u16, recovery: CheckpointRecovery,
) -> bool {
    let held = !anchor.empty && checkpoint_in_turn_rule(anchor, agent, true);
    let later = agent.last_sequence - anchor.after_sequence;
    &&& recovery is Restore <==> checkpoint_current_rule(anchor, agent, true)
    &&& recovery is CheckRows <==> held && 0 < later <= page
    &&& recovery is Stale <==> held && later != 0 && !(0 < later <= page)
    &&& recovery matches CheckpointRecovery::CheckRows(count) ==> count == later
}

pub open spec fn reconnection_row_rule(
    after_sequence: u64, offset: usize, same_agent: bool, sequence: u64, publishes_connection: bool, keeps: bool,
) -> bool {
    keeps <==> same_agent && publishes_connection && sequence == after_sequence + offset + 1
}

/// The update left the conversation, its generation and its turn alone.
pub open spec fn position_kept(current: ConversationPosition<'_>, next: ConversationPosition<'_>) -> bool {
    named(current.conversation_id) == named(next.conversation_id)
        && current.runtime_generation == next.runtime_generation && current.active_turn == next.active_turn
}

/// An idle Agent moved to the generation that an empty checkpoint already belongs to.
pub open spec fn replacement_adopted(anchor: CheckpointAnchor<'_>, current: ConversationPosition<'_>, next: ConversationPosition<'_>) -> bool {
    &&& named(next.conversation_id) == Some(anchor.conversation_id@) && named(current.conversation_id) == named(next.conversation_id)
    &&& next.runtime_generation == Some(anchor.runtime_generation) && current.runtime_generation != next.runtime_generation
    &&& current.active_turn is None && next.active_turn is None && anchor.active_turn is None && anchor.empty
}

/// The runtime of the checkpoint's own running turn was replaced after its text was published.
pub open spec fn turn_reconnected(anchor: CheckpointAnchor<'_>, current: ConversationPosition<'_>, next: ConversationPosition<'_>) -> bool {
    &&& checkpoint_in_turn_rule(anchor, current, true) && named(current.conversation_id) == named(next.conversation_id)
    &&& current.active_turn is Some && next.active_turn == current.active_turn && anchor.text_published
    &&& next.runtime_generation is Some && next.runtime_generation->0 > 0 && next.runtime_generation != current.runtime_generation
}

/// An idle Agent started a turn right after its empty, current checkpoint.
pub open spec fn turn_started(anchor: CheckpointAnchor<'_>, current: ConversationPosition<'_>, next: ConversationPosition<'_>) -> bool {
    &&& checkpoint_current_rule(anchor, current, true) && anchor.empty && current.active_turn is None
    &&& named(current.conversation_id) == named(next.conversation_id) && current.runtime_generation == next.runtime_generation
    &&& next.active_turn is Some && next.active_turn->0 > 0 && next.last_sequence >= anchor.after_sequence
}

pub open spec fn checkpoint_advance_rule(
    anchor: CheckpointAnchor<'_>, current: ConversationPosition<'_>, next: ConversationPosition<'_>, advance: CheckpointAdvance,
) -> bool {
    let kept = position_kept(current, next);
    let was_current = checkpoint_current_rule(anchor, current, true);
    &&& advance is Keep <==> kept && !was_current
    &&& advance is Follow <==> (kept && was_current) || replacement_adopted(anchor, current, next) || turn_started(anchor, current, next)
    &&& advance is Reconnect <==> turn_reconnected(anchor, current, next)
    &&& advance matches CheckpointAdvance::Reconnect { runtime_generation, after_sequence } ==>
        next.runtime_generation == Some(runtime_generation)
        && after_sequence == if was_current && next.last_sequence >= anchor.after_sequence { next.last_sequence } else { anchor.after_sequence }
    &&& advance matches CheckpointAdvance::DropMessage { keep_output } ==> (keep_output <==>
        named(current.conversation_id) == named(next.conversation_id) && current.runtime_generation == next.runtime_generation)
}

pub open spec fn checkpoint_shape_valid_rule(shape: CheckpointShape, most_message_bytes: usize, most_rows: usize, valid: bool) -> bool {
    let named_well = shape.update_id_valid && shape.fingerprint_valid && 0 < shape.conversation_id_bytes <= 4096
        && (shape.message_id_bytes is Some ==> shape.message_id_bytes->0 <= 4096);
    let turn_well = shape.active_turn != Some(0u64) && (shape.active_turn is None ==> shape.message_bytes == 0);
    let message_well = shape.message_bytes <= most_message_bytes && (shape.text_published ==> shape.message_bytes > 0);
    valid <==> shape.version == 1 && shape.runtime_generation > 0 && named_well && turn_well && message_well
        && !shape.working_state && shape.appended_rows <= most_rows
}

pub open spec fn appended_row_valid_rule(previous: Option<u64>, sequence: u64, after_sequence: u64, valid: bool) -> bool {
    valid <==> 0 < sequence <= after_sequence && (previous is Some ==> previous->0 + 1 == sequence)
}

}
