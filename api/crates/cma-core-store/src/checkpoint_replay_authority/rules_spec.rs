verus! {
    pub open spec fn record_of_update_rule(recorded: Option<&str>, update: &str, found: bool) -> bool {
        found == (recorded is Some && recorded->0@ == update@)
    }

    pub open spec fn lease_to_record_rule<T>(recorded: Option<T>, current: Option<T>, lease: Option<T>) -> bool {
        &&& recorded is Some ==> lease == recorded
        &&& recorded is None ==> lease == current
    }

    pub open spec fn replay_lease_rule(recorded: Option<bool>, current: CurrentLease, fence: u64, leased: bool, holds: bool) -> bool {
        &&& recorded is Some ==> holds == recorded->0
        &&& recorded is None ==> holds == (
            (current is Absent && fence == 0 && !leased) || (current == CurrentLease::Settled(fence) && 0 < fence))
    }

    pub open spec fn replayed_agent_rule(same: SameAgent, unchanged: bool) -> bool {
        let created = same.id && same.created_at && same.creation_key && same.creation_fingerprint;
        let state = same.next_fence && same.status && same.stop_reason;
        let turn = same.conversation && same.generation && same.turn_timeout && same.active_turn;
        unchanged == (created && state && turn)
    }

    pub open spec fn replayable_status_rule(live: bool, failed: bool, capacity: bool, answers: bool) -> bool {
        answers == (live || failed && capacity)
    }

    pub open spec fn replay_position_rule(at: ReplayPosition, holds: bool) -> bool {
        let stands = at.stored || at.repaired == Some(true);
        let turn = if at.closes_turn { at.after == at.last } else { !at.timeout_blocks };
        holds == (stands && turn)
    }

    pub open spec fn checkpoint_answer_rule(stored: Option<SameCheckpoint>, answer: ReplayAnswer) -> bool {
        let known = stored is Some && stored->0.update;
        let content = stored->0.fingerprint && stored->0.conversation && stored->0.generation
            && stored->0.active_turn && stored->0.output && stored->0.outcome;
        &&& answer is New <==> !known
        &&& answer is Recorded <==> known && content
    }

    pub open spec fn anchor_reached_rule(required: bool, stored: Option<u64>, next: u64, reached: bool) -> bool {
        reached == (required ==> stored is Some && next <= stored->0)
    }

    pub open spec fn checkpoint_read_on_rule(segmented: bool, same: bool, on: bool) -> bool {
        on == (segmented ==> same)
    }
}
