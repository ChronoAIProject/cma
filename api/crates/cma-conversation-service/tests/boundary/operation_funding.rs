use cma_conversation_service::operation_funding::rules::{
    funded_parent, funding_outcome, FundingEvidence, FundingOutcome,
};

#[test]
fn funding_preserves_owner_and_write_evidence() {
    assert!(funded_parent("owner", "owner"));
    assert!(!funded_parent("owner", "other"));
    assert!(funding_outcome::<u8>(FundingEvidence::Finished, None) == FundingOutcome::Confirm);
    assert!(
        funding_outcome::<u8>(FundingEvidence::NotStarted, None)
            == FundingOutcome::RefuseBeforeWrite(
                "the model gateway did not admit the funded request"
            )
    );
    assert!(
        funding_outcome::<u8>(FundingEvidence::NotStarted, Some("initial error"))
            == FundingOutcome::RefuseBeforeWrite("initial error")
    );
    assert!(
        funding_outcome(FundingEvidence::ReadbackFailed(7u8), None) == FundingOutcome::Reconcile(7)
    );
    assert!(
        funding_outcome(FundingEvidence::ReadbackFailed(7u8), Some("initial error"))
            == FundingOutcome::Ambiguous
    );
}
