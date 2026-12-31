use cma_conversation_service::operation_funding::rules::{
    funded_input_available, funded_parent, funding_outcome, FundingEvidence, FundingOutcome,
};

#[test]
fn required_model_credit_needs_the_original_funded_message() {
    assert!(!funded_input_available(true, None::<u64>));
    assert!(funded_input_available(true, Some(1u64)));
    assert!(funded_input_available(false, None::<u64>));
    assert!(funded_input_available(false, Some(1u64)));
}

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
