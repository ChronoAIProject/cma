use cma_operation_runner::fenced_timeout::prepared_create_store_rules::{
    prepared_checkpoint_cas, prepared_owned_runtime_matches, prepared_publication_receipt_matches,
    prepared_rollback_read_allowed, PreparedCheckpointObservation, PreparedCheckpointStep,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

#[test]
fn rollback_checkpoint_requires_the_original_prior_evidence() {
    use MajorOpKind::{ClaimPreparedSandbox, CreateWorkspace, ProvisionSandbox};
    use OpExecPhase::{Executing, FencingRollback};
    use PreparedCheckpointObservation::{Kind, Phase, Prior, WriteMatched};
    use PreparedCheckpointStep::*;

    let plan = prepared_checkpoint_cas::<u64>;
    assert_eq!(plan(Phase(Executing)), Conflict);
    assert_eq!(plan(Phase(FencingRollback)), BuildPhaseSelector);
    assert_eq!(plan(Kind(ClaimPreparedSandbox)), Prepared);
    assert_eq!(plan(Kind(ProvisionSandbox)), DetachedOnly);
    assert_eq!(plan(Kind(CreateWorkspace)), Conflict);
    assert_eq!(plan(Prior(None)), RequireAbsent);
    assert_eq!(plan(Prior(Some(71))), RequireOriginal(71));
    assert_eq!(plan(WriteMatched(1)), Applied);
    assert_eq!(plan(WriteMatched(0)), Superseded);
    assert_eq!(plan(WriteMatched(2)), Superseded);
}

#[test]
fn claimed_preparation_keeps_its_exact_runtime_process() {
    let expected = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-version".into(),
        provision_generation: Some(7),
        bound_at: "fixture-original".into(),
    };
    let rebound = RuntimeBinding {
        bound_at: "fixture-rebound".into(),
        ..expected.clone()
    };
    let restarted = RuntimeBinding {
        boot_id: None,
        ..rebound.clone()
    };
    let new_generation = RuntimeBinding {
        provision_generation: Some(8),
        ..rebound.clone()
    };
    assert!(prepared_owned_runtime_matches(
        Some(&expected),
        Some(&rebound)
    ));
    assert!(!prepared_owned_runtime_matches(
        Some(&expected),
        Some(&restarted)
    ));
    assert!(!prepared_owned_runtime_matches(
        Some(&expected),
        Some(&new_generation)
    ));
    assert!(!prepared_owned_runtime_matches(None, None));
}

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
