use cma_operation_runner::fenced_timeout::create_rollback_completion_rules::{
    create_rollback_completion, CreateRollbackAction, CreateRollbackObservation,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

pub fn check_create_rollback_completion(observed: CreateRollbackObservation<u64, u64>) {
    let action = create_rollback_completion(observed);
    let staged = create_rollback_completion::<u64, u64>(
        CreateRollbackObservation::Staged(Ok(Confirmed::Replayed(()))),
    );
    let aborted = create_rollback_completion::<u64, u64>(
        CreateRollbackObservation::Aborted(Confirmed::Replayed(())),
    );
    let unknown = create_rollback_completion::<u64, u64>(CreateRollbackObservation::Unknown(41));
    let refused = create_rollback_completion::<u64, u64>(
        CreateRollbackObservation::Readback(Confirmed::Superseded),
    );
    assert((action is ReadTerminal <==> observed is Unknown) && (unknown matches CreateRollbackAction::ReadTerminal(error) && error == 41) && (staged matches CreateRollbackAction::Abort(Ok(result)) && result is Replayed) && (aborted matches CreateRollbackAction::Finish { result, wake_outbox } && result is Replayed && wake_outbox) && (refused matches CreateRollbackAction::Finish { result, wake_outbox } && result is Superseded && !wake_outbox)); // checks create_rollback_completion_result with create_rollback_completion_client::check_create_rollback_completion in fenced_timeout::create_rollback_completion::rollback_wakes_only_after_commit_or_authoritative_replay
}

}
