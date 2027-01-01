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

#[test]
fn funding_check_keeps_the_admitted_message_and_configured_port() {
    use cma_conversation_service::operation_funding::rules::{funding_check, FundingCheck};

    let port = 14u64;
    let message = 21u64;
    assert!(matches!(funding_check(false, None::<&u64>, None::<&u64>), FundingCheck::Skip));
    assert!(matches!(funding_check(false, Some(&port), None::<&u64>), FundingCheck::Skip));
    assert!(matches!(funding_check(true, Some(&port), None::<&u64>), FundingCheck::Unsupported));
    for required in [false, true] {
        assert!(matches!(funding_check(required, None::<&u64>, Some(&message)), FundingCheck::Unsupported));
        let FundingCheck::Check { funding, message: admitted } =
            funding_check(required, Some(&port), Some(&message))
        else {
            panic!("configured funding must check the admitted message");
        };
        assert!(std::ptr::eq(funding, &port));
        assert!(std::ptr::eq(admitted, &message));
    }
}
