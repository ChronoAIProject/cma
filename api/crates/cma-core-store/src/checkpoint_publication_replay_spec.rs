verus! {

#[verifier::prophetic]
pub open spec fn checkpoint_replay_action_rule<
    'a, C, E, Equal: FnOnce(&'a C, &'a C) -> bool, Prefix: FnOnce() -> Result<bool, E>,
>(
    actual: Option<&'a C>, expected: &'a C, phase: CheckpointReplay, same_checkpoint: Equal,
    read_prefix: Prefix, result: Result<CheckpointReplayAction, E>,
) -> bool {
    match actual {
        None => result == Ok::<CheckpointReplayAction, E>(CheckpointReplayAction::Refuse),
        Some(saved) => exists |same: bool| #[trigger] same_checkpoint.ensures((saved, expected), same)
            && match (same, phase) {
                (false, _) => result == Ok::<CheckpointReplayAction, E>(CheckpointReplayAction::Refuse),
                (true, CheckpointReplay::Publication) =>
                    result == Ok::<CheckpointReplayAction, E>(CheckpointReplayAction::ReadReceipt),
                (true, CheckpointReplay::Capacity { publication_checked }) =>
                    exists |prefix: Result<bool, E>| #[trigger] read_prefix.ensures((), prefix)
                        && match prefix {
                            Err(error) => result == Err(error),
                            Ok(present) => match result {
                                Ok(CheckpointReplayAction::Refuse) => !present,
                                Ok(CheckpointReplayAction::ReadReceipt) => present && !publication_checked,
                                Ok(CheckpointReplayAction::Qualified) => present && publication_checked,
                                Err(_) => false,
                            },
                        },
            },
    }
}

#[verifier::prophetic]
pub open spec fn same_checkpoint_confirmed<'a, C, Equal: FnOnce(&'a C, &'a C) -> bool>(
    same_checkpoint: Equal, saved: &'a C, expected: &'a C,
) -> bool {
    same_checkpoint.ensures((saved, expected), true)
}


#[verifier::prophetic]
pub open spec fn checkpoint_replay_answers<'a, C, E, Equal: FnOnce(&'a C, &'a C) -> bool, Prefix: FnOnce() -> Result<bool, E>>(
    actual: Option<&'a C>, expected: &'a C, phase: CheckpointReplay, compare: Equal, prefix: Prefix,
) -> bool {
    actual matches Some(saved) ==> {
        &&& compare.requires((saved, expected))
        &&& exists |answer: bool| #[trigger] compare.ensures((saved, expected), answer)
        &&& !(compare.ensures((saved, expected), true) && compare.ensures((saved, expected), false))
        &&& (phase is Capacity && same_checkpoint_confirmed(compare, saved, expected)
            ==> checkpoint_read_answers_once(prefix))
    }
}

/// A reached observation gives one complete result, including any error.
#[verifier::prophetic]
pub open spec fn checkpoint_read_answers_once<T, F: FnOnce() -> T>(read: F) -> bool {
    &&& read.requires(())
    &&& exists |answer: T| #[trigger] read.ensures((), answer)
    &&& forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
            ==> first == second
}

}
