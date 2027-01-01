use cma_usage::billing_store_rules::{
    billing_begin, billing_claim_write, billing_finish, FinishError,
};

#[test]
fn billing_storage_keeps_the_single_write_and_uncertain_outcome() {
    assert!(!billing_claim_write(0));
    assert!(billing_claim_write(1));
    assert!(!billing_claim_write(2));
    assert_eq!(billing_begin(false), None);
    assert_eq!(billing_begin(true), Some("provider_outcome_unknown"));
    let delivered = billing_finish(None);
    assert!(delivered.delivered);
    assert!(matches!(delivered.error, FinishError::Clear));
    let refused = billing_finish(Some("provider_rejected_events"));
    assert!(!refused.delivered);
    assert!(matches!(
        refused.error,
        FinishError::RetainOrRecord {
            uncertain: "provider_outcome_unknown",
            received: "provider_rejected_events",
        }
    ));
}
