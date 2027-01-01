//! Checkpoint and retained prefix qualification before replaying a receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_publication_replay_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CheckpointReplay {
    Publication,
    Capacity { publication_checked: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointReplayAction {
    Refuse,
    ReadReceipt,
    Qualified,
}

/// Replay requires the exact expected checkpoint. Capacity also requires the
/// stored prefix and reads its receipt only when publication did not check one.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    requires
        actual matches Some(saved) ==> same_checkpoint.requires((saved, expected)),
        (actual matches Some(saved) && phase is Capacity
            && same_checkpoint_confirmed(same_checkpoint, saved, expected)) ==> read_prefix.requires(()),
    ensures checkpoint_replay_action_rule(actual, expected, phase, same_checkpoint, read_prefix, action)
))]
pub fn checkpoint_replay_action<'a, C, E>(
    actual: Option<&'a C>,
    expected: &'a C,
    phase: CheckpointReplay,
    same_checkpoint: impl FnOnce(&'a C, &'a C) -> bool,
    read_prefix: impl FnOnce() -> Result<bool, E>,
) -> Result<CheckpointReplayAction, E> {
    let Some(saved) = actual else {
        return Ok(CheckpointReplayAction::Refuse);
    };
    if !same_checkpoint(saved, expected) {
        return Ok(CheckpointReplayAction::Refuse);
    }
    match phase {
        CheckpointReplay::Publication => Ok(CheckpointReplayAction::ReadReceipt),
        CheckpointReplay::Capacity { publication_checked } => {
            if !read_prefix()? {
                return Ok(CheckpointReplayAction::Refuse);
            }
            if publication_checked {
                Ok(CheckpointReplayAction::Qualified)
            } else {
                Ok(CheckpointReplayAction::ReadReceipt)
            }
        }
    }
}
