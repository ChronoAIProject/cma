use cma_operation_runner::agent_create::*;
use vstd::prelude::*;

verus! {

pub fn check_agent_create_end(now_ms: i64, attempts: u32) {
    let active = AgentCreatePhase::Open {
        stage: AgentCreateStage::Preparation,
        progress_at_ms: 1000i64,
        readback: AgentCreateReadback::CurrentAndIncomplete,
    };
    let block = AgentCreateOwnerAction::RepositoryAccess;
    let parked = decide_agent_create(
        1000i64, now_ms, attempts, AgentCreateOutcome::<u8, u8>::OwnerAction(block), active,
    );
    let expected = AgentCreateEnd::KeepWaiting(AgentCreateWait::Parked(block));
    assert(parked == expected); // checks agent_create_end_result with check_agent_create_end in agent_create::agent_create_respects_authoritative_settlement

    let expired = decide_agent_create(
        1000i64, 601_000i64, 1u32, AgentCreateOutcome::<u8, u8>::Unavailable, active,
    );
    assert(expired == AgentCreateEnd::FailTerminal(AgentCreateFailure::Stalled(AgentCreateStage::Preparation)));

    let unknown = AgentCreatePhase::Open {
        stage: AgentCreateStage::Preparation,
        progress_at_ms: 1000i64,
        readback: AgentCreateReadback::Inconclusive,
    };
    let unresolved = decide_agent_create(
        1000i64, 601_000i64, 1u32, AgentCreateOutcome::<u8, u8>::Pending, unknown,
    );
    assert(unresolved == AgentCreateEnd::KeepWaiting(AgentCreateWait::ReconcileOnly));
    let published = decide_agent_create(
        1000i64, 601_000i64, 1u32, AgentCreateOutcome::<u8, u8>::VerifiedSuccess(27u8), unknown,
    );
    assert(published == AgentCreateEnd::KeepWaiting(AgentCreateWait::PublishSuccess(27u8)));

    let retry = decide_agent_create(
        1000i64, 600_999i64, u32::MAX, AgentCreateOutcome::<u8, u8>::Unavailable, active,
    );
    assert(retry == AgentCreateEnd::RetryAt(601_000i64));
}

}
