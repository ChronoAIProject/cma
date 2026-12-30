verus! {

pub open spec fn new_cleanup_sequence(previous: Option<u64>, next: Option<CleanupOperation>) -> bool {
    match next { Some(operation) => previous != Some(operation.sequence), None => false }
}

pub open spec fn cleanup_operation_rule(
    previous: Option<u64>, next: Option<CleanupOperation>, result: Option<NewOperation>,
) -> bool {
    match next {
        Some(operation) if previous != Some(operation.sequence) => match result {
            Some(projected) => projected.sends_message == (operation.intent is SendMessage)
                && projected.turn_sequence == operation.turn,
            None => false,
        },
        _ => result is None,
    }
}

pub open spec fn cleanup_mutation_rule(facts: CleanupMutation, result: bool) -> bool {
    let queue_admitted = forall |i: int| 0 <= i < facts.next_queue@.len()
        ==> super::queued_sequence(facts.previous_queue@, #[trigger] facts.next_queue@[i]);
    let stable_turn = !(facts.logs_turn_start || (!facts.had_first_message && facts.has_first_message));
    let operation_admitted = if new_cleanup_sequence(facts.previous_operation, facts.next_operation) {
        let operation = facts.next_operation->Some_0;
        operation.intent is Control && (!facts.logs_owner_message || facts.active_turn == Some(operation.turn))
    } else {
        !facts.logs_owner_message
    };
    result == (queue_admitted && stable_turn && operation_admitted)
}

}
