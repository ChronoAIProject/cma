use cma_operation_runner::fenced_timeout::create_publication_precommit_rules::{
    create_publication_precommit, CreatePrecommitAction, CreatePrecommitObservation,
    CreateStagingRefusal,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

pub fn check_create_publication_precommit(staged: Result<Confirmed<()>, CreateStagingRefusal<u64>>) {
    let ghost applied_stage = staged matches Ok(result) && result is Applied;
    let action = create_publication_precommit(CreatePrecommitObservation::Staged(staged));
    let applied = create_publication_precommit::<u64>(
        CreatePrecommitObservation::Staged(Ok(Confirmed::Applied(()))),
    );
    let exhausted = create_publication_precommit(CreatePrecommitObservation::Aborted {
        refusal: CreateStagingRefusal::WriteConflict(41u64), confirmed: false,
    });
    let retry = create_publication_precommit(CreatePrecommitObservation::Aborted {
        refusal: CreateStagingRefusal::WriteConflict(41u64), confirmed: true,
    });
    let withheld = create_publication_precommit(CreatePrecommitObservation::Aborted {
        refusal: CreateStagingRefusal::Roster(42u64), confirmed: false,
    });
    let refused = create_publication_precommit(CreatePrecommitObservation::Aborted {
        refusal: CreateStagingRefusal::Roster(42u64), confirmed: true,
    });
    let stale = create_publication_precommit::<u64>(CreatePrecommitObservation::Aborted {
        refusal: CreateStagingRefusal::Terminal(Confirmed::StaleFence), confirmed: true,
    });
    assert((action is Commit <==> applied_stage) && applied is Commit && (exhausted matches CreatePrecommitAction::ReturnError(error) && error == 41) && (retry matches CreatePrecommitAction::ClearAndConsiderRetry(error) && error == 41) && withheld is UnconfirmedRosterAbort && (refused matches CreatePrecommitAction::ClearAndReportRoster(error) && error == 42) && (stale matches CreatePrecommitAction::ClearAndReturn(Ok(result)) && result is StaleFence)); // checks create_publication_precommit_result with create_publication_precommit_client::check_create_publication_precommit in fenced_timeout::create_publication_precommit::a_refused_publication_clears_or_retries_only_after_acknowledged_abort
}

}
