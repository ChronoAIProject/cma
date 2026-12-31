use cma_sandbox_ops::funding::{
    generation, maximum_allocation, FundingError, FundingRuntime, FundingWindow,
    SandboxBillingState,
};
use cma_sandbox_ops::funding_rules::*;
use cma_sandbox_ops::operation_rules::*;
use cma_sandbox_ops::reconciliation_binding_holds::BindingHolds;
use cma_sandbox_ops::reconciliation_direct_update::{
    DirectAttemptOutcome, DirectTaskResult, DirectUpdateQueue,
};
use layer2_core::SandboxId;
use std::time::Duration;
use tokio::time::Instant;

use super::funding_fixture as fixture;

#[test]
fn funding_state_and_deadline_stay_with_exact_runtime_incarnation() {
    let mut sandbox = fixture::sandbox();
    let generation = generation(&sandbox);
    assert_eq!(generation, 1);
    let state = SandboxBillingState::new(&sandbox, generation);
    assert_eq!(state.runtime_generation, 1);
    let allocation = maximum_allocation(&sandbox);
    assert_eq!(
        (
            allocation.running,
            allocation.cpu_millis,
            allocation.memory_mib,
            allocation.disk_gib
        ),
        (true, 1000, 2048, 64)
    );

    let mut window = FundingWindow {
        request_id: "request-old".into(),
        quote_id: "quote-old".into(),
        window_id: "window-old".into(),
        owner_id: sandbox.owner.to_string(),
        sandbox_id: sandbox.id.to_string(),
        runtime_generation: 1,
        allocation,
        covered_from: 100,
        covered_until: 400,
        receipt: serde_json::json!({"version": 1}),
    };
    let target = FundingRuntime::for_state(&state, &sandbox)
        .unwrap()
        .unwrap();
    assert_eq!(target.generation(), 1);
    assert_eq!(target.confirmed(&window).unwrap().until(), 400);

    window.owner_id = "foreign".into();
    let target = FundingRuntime::for_state(&state, &sandbox)
        .unwrap()
        .unwrap();
    assert!(
        matches!(target.confirmed(&window), Err(FundingError::Invalid(detail)) if detail == "funding receipt targets another runtime")
    );

    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(2);
    assert!(FundingRuntime::for_state(&state, &sandbox)
        .unwrap()
        .is_none());
    let stored = serde_json::to_value(&state).unwrap();
    assert_eq!(stored["runtime_generation"], 1);
    assert_eq!(stored["window_slot"], 0);
    assert_eq!(stored["source_fence"], 1);
    assert_eq!(stored["retained_disk_gib"], 64);
}

#[test]
fn funding_rules_preserve_margin_receipt_and_generation_refusals() {
    assert_eq!(funding_current(true, 400, 369), CurrentCoverage::Sufficient);
    assert_eq!(funding_current(true, 400, 370), CurrentCoverage::Renew);
    assert_eq!(
        funding_current(false, 400, 400),
        CurrentCoverage::AllocationExceeded
    );
    assert_eq!(funding_current(true, 400, 400), CurrentCoverage::Expired);
    assert!(funding_live(100, 103, 100));
    assert!(!funding_live(100, 102, 100));
    assert_eq!(
        funding_advance(1, 2, false, true),
        GenerationAdvance::Retained
    );
    assert_eq!(
        funding_advance(1, 3, true, true),
        GenerationAdvance::NonConsecutive
    );
    assert_eq!(
        funding_completion(2, Some(Some(1)), false, 2),
        Completion::Stale
    );
    assert_eq!(
        funding_completion(2, Some(None), true, 2),
        Completion::Conflict
    );
    assert_eq!(
        funding_completion(2, Some(Some(2)), true, 3),
        Completion::Current
    );
    for (from, until, expected) in [
        (400, 700, true),
        (401, 701, false),
        (400, 400, false),
        (399, 699, false),
    ] {
        assert_eq!(
            funding_receipt(
                FundingTerms {
                    request: "r",
                    quote: "q",
                    owner: "o",
                    sandbox: "s",
                    generation: 1
                },
                300,
                ReceiptTerms {
                    identity: FundingTerms {
                        request: "r",
                        quote: "q",
                        owner: "o",
                        sandbox: "s",
                        generation: 1
                    },
                    window: "second",
                    from,
                    until,
                },
                (true, 1, 2, 3),
                (true, 1, 2, 3),
                Some((1, 400)),
            ),
            expected,
        );
    }
}

#[tokio::test(start_paused = true)]
async fn hold_retry_is_durable_locally_until_exact_attempt_resolves() {
    let sandbox = fixture::sandbox();
    let holds = BindingHolds::default();
    holds.begin(&sandbox, &[]).unwrap().unavailable();
    assert!(holds.contains(sandbox.id.as_str()));
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(holds.begin(&sandbox, &[]).is_none());
    tokio::time::advance(Duration::from_secs(1)).await;
    holds.begin(&sandbox, &[]).unwrap().revision_raced();
    assert!(holds.allows_manual_update(&sandbox.id));
    tokio::time::advance(Duration::from_secs(59)).await;
    assert!(holds.begin(&sandbox, &[]).is_none());
    tokio::time::advance(Duration::from_secs(1)).await;
    holds.begin(&sandbox, &[]).unwrap().complete();
    assert!(!holds.contains(sandbox.id.as_str()));
}

#[tokio::test(start_paused = true)]
async fn direct_queue_keeps_exact_identity_and_exclusive_retry_deadline() {
    let mut queue = DirectUpdateQueue::default();
    let now = Instant::now();
    let id = SandboxId("sbx".into());
    queue.ingest(
        [
            (id.clone(), "request".into()),
            (id.clone(), "request".into()),
        ],
        now,
    );
    let mut entry = queue.pop_ready(now).unwrap();
    assert_eq!(entry.sandbox_id, id);
    assert_eq!(entry.request_id, "request");
    assert!(queue.pop_ready(now).is_none());
    entry.record_attempt();
    let retry_at = now + Duration::from_millis(250);
    queue.finish(DirectTaskResult {
        entry,
        outcome: DirectAttemptOutcome::Deferred { retry_at },
    });
    assert_eq!(queue.next_wakeup(), Some(retry_at));
    assert!(queue.pop_ready(now).is_none());
    let entry = queue.pop_ready(retry_at).unwrap();
    assert_eq!(entry.attempts(), 1);
    queue.finish(DirectTaskResult {
        entry,
        outcome: DirectAttemptOutcome::Deferred {
            retry_at: now + Duration::from_secs(60),
        },
    });
    assert!(queue.next_wakeup().is_none());
}

#[test]
fn worker_and_reconciliation_rules_preserve_refusal_precedence() {
    assert!(replaced_runtime(
        "retiring native runtime process was replaced"
    ));
    assert!(!replaced_runtime(
        "retiring native runtime process was replaced: other"
    ));
    assert!(published_probe(100, 130, 30));
    assert!(!published_probe(100, 129, 30));
    assert_eq!(acquisition_delay(false, Some(8), false), 0);
    assert_eq!(acquisition_delay(true, Some(8), true), 4);
    assert_eq!(acquisition_delay(true, Some(8), false), 16);
    assert!(observation_progress((4, 5), (4, 6)));
    assert!(!observation_progress((4, 5), (5, 4)));
    assert!(!cleanup_lease(
        "holder",
        "holder",
        0,
        0,
        Some(std::cmp::Ordering::Less)
    ));
    assert!(cleanup_lease(
        "holder",
        "holder",
        7,
        7,
        Some(std::cmp::Ordering::Less)
    ));
    assert!(!batch_slot(true, 7, 8));
    assert!(batch_slot(false, 7, 8));
    assert!(!batch_slot(false, 8, 8));
    assert_eq!(binding_retry(5), 300);
    assert_eq!(direct_retry(5), 5000);
    assert!(!retire_binding_hold(1, 2, true, true, true, true, false));
    assert!(retire_binding_hold(1, 2, true, true, true, true, true));
    assert_eq!(
        manual_update(
            Some("retained"),
            Some(QueuedUpdate {
                target: "queued",
                started: false,
                failed: false
            }),
            true,
            false,
            false,
            true
        ),
        ManualUpdate::Schedule {
            target: "retained",
            followup: true
        },
    );
    assert_eq!(
        manual_update(
            None,
            Some(QueuedUpdate {
                target: "queued",
                started: false,
                failed: true
            }),
            false,
            true,
            false,
            true
        ),
        ManualUpdate::AlreadyActiveOrOpen,
    );
    assert_eq!(
        runtime_hold("agent_runtime_ledger_hold"),
        RuntimeHold::Ledger
    );
    assert_eq!(
        runtime_hold("agent_runtime_ledger_hold: detail"),
        RuntimeHold::Other
    );
    assert!(skill_locator(2048, "https", true, true, true, true));
    assert!(!skill_locator(2048, "https", true, true, true, false));
}

#[test]
fn skill_archive_and_locator_values_keep_the_existing_format() {
    use cma_sandbox_ops::agent_skills::*;
    assert!(safe_skill_id("component_2-A"));
    assert!(!safe_skill_id("../component"));
    assert!(canonical_ornn_version("0.9"));
    assert!(!canonical_ornn_version("01.9"));
    assert!(!canonical_ornn_version("1.2.3"));
    assert!(safe_skill_name("Component name"));
    assert!(!safe_skill_name(" trailing "));
    assert!(canonical_sha256(&"a".repeat(64)));
    assert!(!canonical_sha256(&"A".repeat(64)));
    let origin = parse_platform_origin("https://example.invalid").unwrap();
    assert_eq!(
        skill_download_url(&origin, "component", "1.2").unwrap().as_str(),
        "https://example.invalid/api/v1/proxy/s/ornn-api/api/v1/skills/component/versions/1.2/download"
    );
    assert!(parse_platform_origin("https://user@example.invalid").is_err());
    assert!(skill_download_url(&origin, "../component", "1.2").is_err());
}

#[test]
fn retry_and_failure_diagnostics_keep_public_classes() {
    use cma_sandbox_ops::agent_worker::support::{adapter_failure, cleanup_failure};
    use cma_sandbox_ops::lifecycle_failure::{
        CauseClass, DetailCode, LifecycleAttempt, Origin, Phase,
    };
    use cma_sandbox_ops::work_retry::{agent_class, has_probe_delay};
    use layer2_core::sandbox::{store::SandboxStoreError, work_retry::WorkRetryClass, AgentStatus};

    assert_eq!(
        agent_class(AgentStatus::Stopping),
        WorkRetryClass::Maintenance
    );
    assert_eq!(agent_class(AgentStatus::Ready), WorkRetryClass::Interactive);
    assert!(!has_probe_delay("malformed", "2026-09-05T00:00:00Z"));
    let failure = adapter_failure(layer3_adapter::AdapterError::AccessRevoked);
    assert_eq!(failure.class(), "agent_access_revoked");
    assert!(!failure.is_retryable());
    let failure = cleanup_failure(layer3_adapter::AdapterError::RuntimeLedgerHold(
        "private".into(),
    ));
    assert!(failure.is_ledger_hold());
    assert!(failure.is_retryable());
    let attempt = LifecycleAttempt::new(Phase::Execution, None);
    let failure = attempt.store(
        Origin::Execute,
        SandboxStoreError::Unavailable("private".into()),
    );
    assert_eq!(
        failure.observation.cause_class,
        CauseClass::StoreUnavailable
    );
    assert_eq!(failure.observation.detail_code, DetailCode::Suppressed);
    assert!(failure.observation.detail_suppressed);
    assert!(!format!("{failure:?}").contains("private"));
}

#[test]
fn alias_protection_rule() {
    use cma_sandbox_ops::reconciliation_binding_holds::BindingResources;
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};
    use std::collections::BTreeSet;

    let mut resources = BindingResources::default();
    resources.include_quarantined(
        BTreeSet::new(),
        BTreeSet::from(["retained-handle".into()]),
        BTreeSet::new(),
        BTreeSet::from(["uid".into()]),
        BTreeSet::new(),
    );
    let mut observed = RuntimeObservation {
        sandbox_id: "foreign".into(),
        generation: 1,
        handle: RuntimeHandle::new("retained-handle"),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    assert!(resources.protects_runtime(&observed));
    observed.handle = RuntimeHandle::new("unrelated-handle");
    assert!(!resources.protects_runtime(&observed));
    let sandbox = fixture::sandbox();
    let mut home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert!(resources.protects_home(&home));
    home.receipt.storage_generation = "unrelated-uid".into();
    assert!(!resources.protects_home(&home));

    assert!(runtime_protection(false, true));
    assert!(!runtime_protection(false, false));
    assert!(home_protection(true, false, false, false));
    assert!(home_protection(false, true, false, false));
    assert!(home_protection(false, false, true, false));
    assert!(home_protection(false, false, false, true));
    assert!(!home_protection(false, false, false, false));
    assert!(claim_protection(true, false, false));
    assert!(claim_protection(false, true, false));
    assert!(claim_protection(false, false, true));
    assert!(!claim_protection(false, false, false));
}

#[test]
fn cleanup_operation_rule() {
    assert!(cleanup_operation(
        CleanupAction::Stop,
        Some((true, CleanupAction::Stop))
    ));
    assert!(cleanup_operation(
        CleanupAction::Delete,
        Some((true, CleanupAction::Delete))
    ));
    assert!(!cleanup_operation(
        CleanupAction::Stop,
        Some((true, CleanupAction::Delete))
    ));
    assert!(!cleanup_operation(
        CleanupAction::Delete,
        Some((true, CleanupAction::Stop))
    ));
    assert!(!cleanup_operation(
        CleanupAction::Stop,
        Some((false, CleanupAction::Stop))
    ));
    assert!(!cleanup_operation(
        CleanupAction::Other,
        Some((true, CleanupAction::Other))
    ));
    assert!(!cleanup_operation(CleanupAction::Delete, None));
}

#[test]
fn binding_runtime_aliases_protect_only_matching_provider_handles() {
    use cma_sandbox_ops::reconciliation_binding_holds::BindingResources;
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};
    use std::collections::BTreeSet;

    let mut resources = BindingResources::default();
    resources.include_quarantined(
        BTreeSet::new(),
        BTreeSet::from(["retained-handle".into()]),
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
    );
    let observation = |id: &str, handle: &str| RuntimeObservation {
        sandbox_id: id.to_owned(),
        generation: 1,
        handle: RuntimeHandle::new(handle),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    let sandbox = fixture::sandbox();
    let mut home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    home.request.sandbox_id = "foreign-id".into();
    assert!(!resources.protects_home(&home));

    resources.include_runtime_aliases(&[
        observation("foreign-id", "retained-handle"),
        observation("unrelated-id", "unrelated-handle"),
        observation("second-retained-id", "retained-handle"),
    ]);
    assert!(resources.protects_home(&home));
    home.request.sandbox_id = "unrelated-id".into();
    assert!(!resources.protects_home(&home));
    home.request.sandbox_id = "second-retained-id".into();
    assert!(resources.protects_home(&home));
}

#[test]
fn global_binding_authority_preserves_both_home_claims_and_every_sandbox() {
    use cma_sandbox_ops::reconciliation_binding_holds::BindingResources;
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool, SandboxSupersededHome};
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (first, _) = super::runtime_authority_fixture();
    let mut second = first.clone();
    second.id = layer2_core::SandboxId("second-sandbox".into());
    second.lifecycle.home = None;
    second.lifecycle.suspended_runtime = second.runtime.take().map(|mut runtime| {
        runtime.runtime_id = "retained-second-runtime".into();
        Box::new(runtime)
    });
    let attachment = super::home_retirement::attachment();
    let mut receipt = attachment.receipt;
    let receipt_claim = &mut receipt.native_authority.as_mut().unwrap().claim;
    receipt_claim.uid = "stored-claim".into();
    let mut assigned = receipt_claim.clone();
    assigned.uid = "assigned-claim".into();
    let home = SandboxHome {
        request: attachment.request,
        receipt: Some(receipt),
        released: false,
        native_pool: Some(Box::new(SandboxNativePool {
            request: assigned.request.clone(),
            claim: Some(assigned.clone()),
            cleanup: None,
            cleaned: false,
        })),
    };
    second.lifecycle.superseded_homes = vec![SandboxSupersededHome {
        restore_id: "restore".into(),
        home: Box::new(home.clone()),
        home_identity: "former-home".into(),
        source_generation: 1,
        superseded_at: "2026-01-01T00:00:00Z".into(),
    }];

    let resources = BindingResources::from_global_authority([&first, &second], &[]);
    let observation = |id: &str, handle: &str| RuntimeObservation {
        sandbox_id: id.to_owned(),
        generation: 1,
        handle: RuntimeHandle::new(handle),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    assert!(resources.protects_runtime(&observation(first.id.as_str(), "unrelated-runtime")));
    assert!(resources.protects_runtime(&observation("foreign-id", "runtime-old")));
    assert!(resources.protects_runtime(&observation("foreign-id", "retained-second-runtime")));
    assert!(!resources.protects_runtime(&observation("foreign-id", "unrelated-runtime")));
    let mut current_home = first.lifecycle.home.as_ref().unwrap().attachment().unwrap();
    current_home.request.sandbox_id = "outside".into();
    current_home.request.volume_id = "outside-volume".into();
    assert!(resources.protects_home(&current_home));
    current_home.receipt.storage_generation = "outside-generation".into();
    assert!(!resources.protects_home(&current_home));
    let mut probe = assigned;
    probe.request.home.sandbox_id = "outside".into();
    probe.request.home.volume_id = "outside-volume".into();
    assert!(resources.protects_claim(&probe));
    probe.uid = "stored-claim".into();
    assert!(resources.protects_claim(&probe));
    probe.uid = "outside-claim".into();
    assert!(!resources.protects_claim(&probe));
    let mut observed_home = layer3_adapter::HomeVolumeAttachment {
        request: home.request,
        receipt: home.receipt.unwrap(),
    };
    observed_home.request.sandbox_id = "outside".into();
    observed_home.request.volume_id = "outside-volume".into();
    observed_home.receipt.native_authority = None;
    assert!(resources.protects_home(&observed_home));
    observed_home.receipt.storage_generation = "outside-generation".into();
    assert!(!resources.protects_home(&observed_home));
}

#[test]
fn funding_identity_uses_the_originating_lease_or_initial_fallback() {
    let mut sandbox = fixture::sandbox();
    let initial = SandboxBillingState::new(&sandbox, 9);
    assert_eq!(initial.source_operation, format!("{}:initial", sandbox.id));
    assert_eq!(initial.sandbox_id, sandbox.id.as_str());
    assert_eq!(initial.owner_id, sandbox.owner.as_str());
    assert_eq!(initial.runtime_generation, 9);
    let stored = serde_json::to_value(&initial).unwrap();
    assert_eq!(stored["source_fence"], 1);
    assert_eq!(stored["window_slot"], 0);
    assert_eq!(
        uuid::Uuid::parse_str(&initial.operation_id)
            .unwrap()
            .get_version_num(),
        4
    );

    let lease = serde_json::from_value(serde_json::json!({
        "op_id": "retained-lease",
        "op_kind": "revive_sandbox",
        "op_fence": 8,
        "admitted_fence": 7,
        "owner_member": "replacement",
        "lease_until_ms": 1000,
        "deadline_at_ms": 2000,
        "phase": "executing",
    }))
    .unwrap();
    sandbox.hydrate_operation_lease(Some(lease));
    sandbox.lifecycle.home = None;
    let retained = SandboxBillingState::new(&sandbox, 9);
    let stored = serde_json::to_value(&retained).unwrap();
    assert_eq!(retained.source_operation, "retained-lease");
    assert_eq!(stored["source_fence"], 7);
    assert_eq!(stored["window_slot"], 0);
    assert_ne!(retained.operation_id, initial.operation_id);
    let allocation = maximum_allocation(&sandbox);
    assert_eq!(
        (
            allocation.running,
            allocation.cpu_millis,
            allocation.memory_mib,
            allocation.disk_gib
        ),
        (true, 1000, 2048, 0)
    );
}
