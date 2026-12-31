use cma_conversation_service::operation_outcome::rules::*;

#[test]
fn operation_outcome_requires_exact_sequence() {
    let recovery = StoredOutcome {
        sequence: 7,
        delivery: AgentOperationDelivery::RecoveryRequired,
        detail: Some("held"),
    };
    assert_eq!(durable_outcome(7, None, WriteReply::Confirmed), Outcome::Replaced);
    assert_eq!(durable_outcome(8, Some(recovery), WriteReply::Confirmed), Outcome::Replaced);
    assert_eq!(durable_outcome(7, Some(recovery), WriteReply::Confirmed), Outcome::ApplyReply);
    assert_eq!(durable_outcome(7, Some(recovery), WriteReply::Ambiguous), Outcome::Recovering(Some("held")));
    let unwritten = StoredOutcome { delivery: AgentOperationDelivery::PreWriteFailed, ..recovery };
    assert_eq!(durable_outcome(7, Some(unwritten), WriteReply::Confirmed), Outcome::Unwritten(Some("held")));
    let observed = StoredOutcome { delivery: AgentOperationDelivery::ExecutionObserved, ..recovery };
    assert_eq!(durable_outcome(7, Some(observed), WriteReply::Unwritten), Outcome::AlreadyWritten);
    let lost = StoredOutcome { delivery: AgentOperationDelivery::RuntimeLost, ..recovery };
    assert_eq!(durable_outcome(7, Some(lost), WriteReply::Ambiguous), Outcome::ApplyReply);
}
