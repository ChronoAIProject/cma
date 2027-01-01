use cma_core_store::creation_settlement::rules::*;

#[test]
fn string_claim_keeps_the_original_token() {
    assert!(matches!(
        lifecycle_settlement_route(Some("claim:fixture:7")),
        SettlementRoute::Claimed("claim:fixture:7")
    ));
    assert!(matches!(
        lifecycle_settlement_route(None),
        SettlementRoute::ReadPredecessor(["status", "op_lease", "lease_token", "lease_expires_at"])
    ));
}

#[test]
fn predecessor_requires_the_exact_claim_and_bson_expiry() {
    let current = StoredLifecycleToken::Claim(Some(("fixture-holder", 7)));
    assert!(lifecycle_predecessor_claim(
        current,
        Some("fixture-holder"),
        Some(7),
        StoredLifecycleExpiry::Date
    ));
    assert!(!lifecycle_predecessor_claim(
        current,
        Some("foreign-holder"),
        Some(7),
        StoredLifecycleExpiry::Date
    ));
    assert!(!lifecycle_predecessor_claim(
        current,
        Some("fixture-holder"),
        Some(8),
        StoredLifecycleExpiry::Date
    ));
    assert!(!lifecycle_predecessor_claim(
        current,
        Some("fixture-holder"),
        Some(7),
        StoredLifecycleExpiry::WrongType
    ));
    assert!(lifecycle_predecessor_claim(
        StoredLifecycleToken::Absent,
        None,
        None,
        StoredLifecycleExpiry::Absent
    ));
    assert!(!lifecycle_predecessor_claim(
        StoredLifecycleToken::Absent,
        None,
        None,
        StoredLifecycleExpiry::Date
    ));
}
