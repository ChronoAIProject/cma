use cma_sandbox_domain::checkpoint::{checkpoint_evictions, checkpoint_publication_replays, validate_checkpoint_history};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_retained_checkpoint_history() {
    let latest = &2u64;
    let previous = &1u64;
    let invalid_latest = &4u64;
    let invalid_previous = &3u64;
    let validate = |record: &u64| -> (result: Result<(), SandboxModelError>)
        ensures result == match *record {
            4 => Err(SandboxModelError::InvalidValue { field: "latest refused" }),
            3 => Err(SandboxModelError::InvalidValue { field: "previous refused" }),
            _ => Ok(()),
        },
    {
        match *record {
            4 => Err(SandboxModelError::InvalidValue { field: "latest refused" }),
            3 => Err(SandboxModelError::InvalidValue { field: "previous refused" }),
            _ => Ok(()),
        }
    };
    let epoch = |record: &u64| -> (value: u64)
        requires *record <= 2,
        ensures value == *record,
    { *record };
    let ghost invalid = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.checkpoint" });
    let ghost latest_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "latest refused" });
    let ghost previous_error = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "previous refused" });
    assert(validate.ensures((invalid_latest,), latest_error));
    assert(validate.ensures((invalid_previous,), previous_error));
    assert(validate.ensures((latest,), Ok(())));
    assert(validate.ensures((previous,), Ok(())));
    assert(epoch.ensures((latest,), 2));
    assert(epoch.ensures((previous,), 1));
    let empty = validate_checkpoint_history(None, None, validate, epoch);
    let orphan = validate_checkpoint_history(None, Some(invalid_previous), validate, epoch);
    let first = validate_checkpoint_history(Some(invalid_latest), Some(invalid_previous), validate, epoch);
    let next = validate_checkpoint_history(Some(latest), Some(invalid_previous), validate, epoch);
    let equal = validate_checkpoint_history(Some(latest), Some(latest), validate, epoch);
    let reversed = validate_checkpoint_history(Some(previous), Some(latest), validate, epoch);
    let ordered = validate_checkpoint_history(Some(latest), Some(previous), validate, epoch);
    assert(empty == Ok(()) && orphan == invalid && first == latest_error && next == previous_error && equal == invalid && reversed == invalid && ordered == Ok(())); // checks checkpoint_history_rule with checkpoint_history_client::check_retained_checkpoint_history in checkpoint_capture_preservation::checkpoint_history_checks_legacy_pair_before_accepting_epochs
}

pub fn check_checkpoint_publication_permission() {
    let latest = &(2u64, 1u8);
    let equal_epoch = &(2u64, 2u8);
    let older = &(1u64, 2u8);
    let newer = &(3u64, 2u8);
    let equal = |left: &(u64, u8), right: &(u64, u8)| -> (same: bool)
        ensures same == (left.0 == right.0 && left.1 == right.1),
    { left.0 == right.0 && left.1 == right.1 };
    let epoch = |record: &(u64, u8)| -> (value: u64)
        ensures value == record.0,
    { record.0 };
    assert(equal.ensures((latest, latest), true));
    assert(equal.ensures((latest, equal_epoch), false));
    assert(equal.ensures((latest, older), false));
    assert(equal.ensures((latest, newer), false));
    assert(epoch.ensures((latest,), 2));
    assert(epoch.ensures((equal_epoch,), 2));
    assert(epoch.ensures((older,), 1));
    assert(epoch.ensures((newer,), 3));
    let first = checkpoint_publication_replays(None, latest, equal, epoch);
    let replay = checkpoint_publication_replays(Some(latest), latest, equal, epoch);
    let different = checkpoint_publication_replays(Some(latest), equal_epoch, equal, epoch);
    let stale = checkpoint_publication_replays(Some(latest), older, equal, epoch);
    let replacement = checkpoint_publication_replays(Some(latest), newer, equal, epoch);
    let ghost invalid = Err::<bool, SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.checkpoint" });
    assert(first == Ok(false) && replay == Ok(true) && different == invalid && stale == invalid && replacement == Ok(false)); // checks checkpoint_publication_permission_rule with checkpoint_history_client::check_checkpoint_publication_permission in checkpoint_capture_preservation::checkpoint_publication_preserves_legacy_pair_on_replay_and_refusal
}

pub fn check_checkpoint_evictions() {
    let empty = checkpoint_evictions::<u64>(None, None);
    let one = checkpoint_evictions(None, Some(2u64));
    let both = checkpoint_evictions(Some(1u64), Some(2u64));
    assert(empty@ =~= seq![] && one@ =~= seq![2u64] && both@ =~= seq![1u64, 2u64]); // checks checkpoint_evictions_rule with checkpoint_history_client::check_checkpoint_evictions in checkpoint_capture_preservation::checkpoint_publication_preserves_legacy_pair_on_replay_and_refusal
}

}
