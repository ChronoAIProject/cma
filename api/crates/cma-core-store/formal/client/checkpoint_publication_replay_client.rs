use cma_core_store::checkpoint_publication_replay::{
    checkpoint_replay_action, CheckpointReplay, CheckpointReplayAction,
};
use vstd::prelude::*;

verus! {

pub fn check_checkpoint_replay_action() {
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let prefix = || -> (out: Result<bool, u64>) ensures out == Ok(true) { Ok(true) };
    let capacity = checkpoint_replay_action(
        Some(&41), &41, CheckpointReplay::Capacity { publication_checked: false }, equal, prefix,
    );
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let no_read = || -> (out: Result<bool, u64>) requires false { Err(17) };
    let foreign = checkpoint_replay_action(
        Some(&41), &43, CheckpointReplay::Capacity { publication_checked: true }, equal, no_read,
    );
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let prefix = || -> (out: Result<bool, u64>) ensures out == Err(23u64) { Err(23) };
    let error = checkpoint_replay_action(
        Some(&41), &41, CheckpointReplay::Capacity { publication_checked: true }, equal, prefix,
    );
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let no_read = || -> (out: Result<bool, u64>) requires false { Err(17) };
    let publication = checkpoint_replay_action(Some(&41), &41, CheckpointReplay::Publication, equal, no_read);
    assert(capacity == Ok(CheckpointReplayAction::ReadReceipt)); // checks checkpoint_replay_action_rule with checkpoint_publication_replay_client::check_checkpoint_replay_action in checkpoint_publication_replay::capacity_reads_its_receipt_only_after_qualified_prefix
    assert(foreign == Ok(CheckpointReplayAction::Refuse));
    assert(error == Err(23u64));
    assert(publication == Ok(CheckpointReplayAction::ReadReceipt));
}

}
