use cma_operation_runner::fenced_timeout::prepared_create_store_rules::{
    prepared_publication_receipt_matches, prepared_rollback_read_allowed,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[test]
fn publication_keeps_the_original_key_under_current_custody() {
    let prepared = MajorOpKind::ClaimPreparedSandbox;
    let original =
        ActiveOpLease::successor(None, "create".into(), prepared, "owner-1".into(), 1_000)
            .expect("initial lease");
    let successor = original
        .take_over("owner-2".into(), original.lease_until_ms)
        .expect("expired writer can be replaced");
    assert_eq!(successor.deadline_at_ms, 31_000);
    assert_eq!(successor.op_fence, 2);

    let original_key = original
        .effect_keys("sandbox")
        .supervisor_operation_key("prepare_agent_resources");
    let successor_key = successor
        .effect_keys("sandbox")
        .supervisor_operation_key("prepare_agent_resources");
    assert_eq!(original_key, successor_key);
    let original_key = original_key.as_str();

    assert!(prepared_publication_receipt_matches(
        prepared,
        2,
        original_key,
        2,
        original_key,
    ));
    assert!(!prepared_publication_receipt_matches(
        prepared,
        2,
        original_key,
        1,
        original_key,
    ));
    assert!(!prepared_publication_receipt_matches(
        prepared,
        2,
        original_key,
        2,
        "other-key",
    ));
    assert!(!prepared_publication_receipt_matches(
        MajorOpKind::ProvisionSandbox,
        2,
        original_key,
        2,
        original_key,
    ));
}

#[test]
fn rollback_read_requires_the_prepared_rollback_phase() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};
    use OpExecPhase::{Executing, FencingRollback};

    assert!(prepared_rollback_read_allowed(
        ClaimPreparedSandbox,
        FencingRollback,
    ));
    assert!(!prepared_rollback_read_allowed(
        ClaimPreparedSandbox,
        Executing
    ));
    assert!(!prepared_rollback_read_allowed(
        ProvisionSandbox,
        FencingRollback
    ));
}
