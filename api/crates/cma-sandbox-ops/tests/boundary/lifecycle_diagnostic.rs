use cma_sandbox_ops::lifecycle_diagnostic_rules::*;

#[test]
fn lifecycle_diagnostic_fresh_rule() {
    assert!(lifecycle_diagnostic_fresh(
        true, true, 4, 4, true, 20, 20_000
    ));
    assert!(lifecycle_diagnostic_fresh(
        true, true, 4, 4, true, 20, 20_999
    ));
    assert!(!lifecycle_diagnostic_fresh(
        true, true, 4, 4, true, 20, 19_999
    ));
    assert!(!lifecycle_diagnostic_fresh(
        true, false, 4, 4, true, 20, 20_000
    ));
    assert!(!lifecycle_diagnostic_fresh(true, true, 0, 0, true, 0, 0));
    assert!(!lifecycle_diagnostic_fresh(true, true, 4, 4, true, 0, -1));
    assert!(!lifecycle_diagnostic_fresh(
        false, true, 4, 4, true, 20, 20_000
    ));
    assert!(!lifecycle_diagnostic_fresh(
        true, true, 4, 3, true, 20, 20_000
    ));
    assert!(!lifecycle_diagnostic_fresh(
        true, true, 4, 4, false, 20, 20_000
    ));
}
#[test]
fn lifecycle_preparation_category_rule() {
    assert_eq!(
        lifecycle_preparation_category(true, "agent_runtime_contract_mismatch"),
        Some("agent_runtime_contract_mismatch")
    );
    assert_eq!(
        lifecycle_preparation_category(true, "agent_runtime_unavailable"),
        Some("agent_runtime_unavailable")
    );
    assert_eq!(
        lifecycle_preparation_category(true, "agent_runtime_unsupported"),
        Some("agent_runtime_unsupported")
    );
    assert_eq!(
        lifecycle_preparation_category(true, "agent_runtime_rejected"),
        Some("agent_runtime_rejected")
    );
    assert_eq!(
        lifecycle_preparation_category(true, "provider private detail"),
        Some("agent_preparation_failed")
    );
    assert_eq!(
        lifecycle_preparation_category(false, "agent_runtime_rejected"),
        None
    );
}
#[test]
fn lifecycle_startup_diagnostic_rule() {
    assert_eq!(
        lifecycle_startup_diagnostic(true, "agent_startup_refused"),
        Some("agent_startup_refused: The receiver refused the admitted Agent startup.")
    );
    assert_eq!(
        lifecycle_startup_diagnostic(true, "agent_startup_deadline"),
        Some("agent_startup_deadline: The admitted Agent startup deadline elapsed.")
    );
    assert_eq!(
        lifecycle_startup_diagnostic(false, "agent_startup_refused"),
        None
    );
    assert_eq!(
        lifecycle_startup_diagnostic(true, "provider private detail"),
        None
    );
}
