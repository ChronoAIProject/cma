use cma_operation_runner::fenced_timeout::create_publication_completion_rules::{
    create_publication_completion, CreateCommitAction, CreateCommitObservation,
    CreatePublicationNotice,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

pub fn check_create_publication_completion(reply: CreateCommitObservation<u64>) {
    let original = create_publication_completion(reply, false, 2);
    let unknown = create_publication_completion(CreateCommitObservation::Unknown(41u64), true, 0);
    let conflict = create_publication_completion(CreateCommitObservation::Retry {
        error: 17u64, write_conflict: true,
    }, true, 0);
    let unrelated = create_publication_completion(CreateCommitObservation::Retry {
        error: 18u64, write_conflict: false,
    }, true, 0);
    let replayed = create_publication_completion::<u64>(
        CreateCommitObservation::Readback(Confirmed::Replayed(())), true, 0,
    );
    let superseded = create_publication_completion::<u64>(
        CreateCommitObservation::Readback(Confirmed::Superseded), false, 2,
    );
    assert((original is ReadTerminal <==> reply is Unknown) && (unknown matches CreateCommitAction::ReadTerminal(error) && error == 41) && (conflict matches CreateCommitAction::ClearAndConsiderRetry(error) && error == 17) && (unrelated matches CreateCommitAction::ReturnError(error) && error == 18) && (replayed matches CreateCommitAction::ClearAndFinish { result, notice } && result is Replayed && notice is SandboxAndAgents) && (superseded matches CreateCommitAction::ClearAndFinish { result, notice } && result is Superseded && notice is None)); // checks create_publication_completion_result with create_publication_completion_client::check_create_publication_completion in fenced_timeout::create_publication_completion::unknown_commit_reads_the_original_receipt_before_clear_or_notify
}

}
