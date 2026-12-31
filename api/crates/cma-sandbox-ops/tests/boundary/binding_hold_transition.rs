use cma_sandbox_ops::operation_rules::{binding_hold_begin, BindingHoldProgress};
use layer2_core::binding_diagnostics::{AdapterFailureClass, HoldPhase, HoldReason};
use std::time::Duration;

use cma_sandbox_ops::reconciliation_binding_holds::BindingHolds;

#[test]
fn retirement_preserves_foreign_and_unresolved_aliases() {
    use cma_sandbox_ops::operation_rules::{binding_alias_member, binding_alias_subset};
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (sandbox, _) = super::runtime_authority_fixture();
    let foreign = RuntimeObservation {
        sandbox_id: "foreign".into(),
        generation: 9,
        handle: RuntimeHandle::new(sandbox.runtime.as_ref().unwrap().runtime_id.as_str()),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    let holds = BindingHolds::default();
    holds
        .begin(&sandbox, std::slice::from_ref(&foreign))
        .unwrap()
        .raced();
    assert!(holds.contains("foreign"));
    assert!(!holds.retire_obsolete(&sandbox));
    assert!(holds.contains("foreign"));

    let holds = BindingHolds::default();
    holds.begin(&sandbox, &[]).unwrap().raced();
    assert!(holds.retire_obsolete(&sandbox));
    assert!(!holds.contains(sandbox.id.as_str()));

    assert!(binding_alias_member(&["wanted"], "wanted"));
    assert!(!binding_alias_member(&[], "wanted"));
    assert!(binding_alias_subset(&["wanted"], &["wanted", "another"]));
    assert!(!binding_alias_subset(&["wanted", "another"], &["wanted"]));
}

#[test]
fn own_manual_hold_refuses_foreign_references() {
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (sandbox, _) = super::runtime_authority_fixture();
    let holds = BindingHolds::default();
    assert!(!holds.allows_manual_update(&sandbox.id));
    holds.begin(&sandbox, &[]).unwrap().revision_raced();
    assert!(holds.has_own_hold_only(&sandbox.id));
    assert!(holds.allows_manual_update(&sandbox.id));

    let mut foreign = sandbox.clone();
    foreign.id = layer2_core::SandboxId("foreign-sandbox".into());
    foreign.lifecycle.home = None;
    let alias = RuntimeObservation {
        sandbox_id: sandbox.id.to_string(),
        handle: RuntimeHandle::new(foreign.runtime.as_ref().unwrap().runtime_id.as_str()),
        generation: 7,
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    holds.begin(&foreign, &[alias]).unwrap().revision_raced();
    assert!(!holds.has_own_hold_only(&sandbox.id));
    assert!(!holds.allows_manual_update(&sandbox.id));
}

#[test]
fn inventory_observation_updates_only_the_exact_existing_hold() {
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (sandbox, _) = super::runtime_authority_fixture();
    let mut other = sandbox.clone();
    other.id = layer2_core::SandboxId("other-hold".into());
    other.runtime.as_mut().unwrap().runtime_id = "other-runtime".into();
    other.lifecycle.home = None;
    let runtime = RuntimeObservation {
        sandbox_id: "inventory-alias".into(),
        generation: 9,
        handle: RuntimeHandle::new(sandbox.runtime.as_ref().unwrap().runtime_id.as_str()),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    let holds = BindingHolds::default();
    let other_attempt = holds.begin(&other, &[]).unwrap();
    holds.observe_inventory(&sandbox, std::slice::from_ref(&runtime));
    assert!(!holds.contains("inventory-alias"));
    assert!(!holds.contains(sandbox.id.as_str()));

    let wanted = holds.begin(&sandbox, &[]).unwrap();
    holds.observe_inventory(&sandbox, &[runtime]);
    assert!(holds.contains("inventory-alias"));
    assert!(!holds.contains("inventory-alias-extra"));

    wanted.complete();
    assert!(!holds.contains("inventory-alias"));
    assert!(holds.contains(other.id.as_str()));
    other_attempt.complete();
}

#[test]
fn begin_preserves_progress_until_the_deadline() {
    let previous = BindingHoldProgress {
        revision: 8,
        attempts: u32::MAX - 1,
        churn: true,
        retrying: Some(false),
    };
    assert_eq!(
        binding_hold_begin(previous, 9, None),
        (
            BindingHoldProgress {
                revision: 9,
                ..previous
            },
            false
        )
    );
    let next = BindingHoldProgress {
        revision: 8,
        attempts: u32::MAX,
        churn: false,
        retrying: Some(true),
    };
    assert_eq!(binding_hold_begin(previous, 7, Some(0)), (next, true));
    assert_eq!(binding_hold_begin(next, 8, Some(1)), (next, true));
}

#[tokio::test(start_paused = true)]
async fn retry_retains_the_first_diagnostic_time() {
    let (sandbox, _) = super::runtime_authority_fixture();
    let holds = BindingHolds::default();
    holds.enable_diagnostics();
    holds.begin(&sandbox, &[]).unwrap().raced();
    let deferred = holds.sample();
    assert_eq!(deferred.holds.len(), 1);
    let first = &deferred.holds[0];
    assert_eq!(first.attempts, 1);
    assert_eq!(first.phase, HoldPhase::Deferred);
    assert_eq!(first.reason, HoldReason::Raced);

    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(holds.begin(&sandbox, &[]).is_none());
    assert_eq!(holds.sample().holds[0].attempts, 1);
    assert!(holds.contains(sandbox.id.as_str()));
    tokio::time::advance(Duration::from_secs(1)).await;
    let attempt = holds.begin(&sandbox, &[]).unwrap();
    let retrying = holds.sample();
    assert_eq!(retrying.holds[0].phase, HoldPhase::Retrying);
    assert_eq!(retrying.holds[0].attempts, 2);
    assert_eq!(retrying.holds[0].first_held_at, first.first_held_at);

    attempt.unavailable();
    let deferred = holds.sample();
    assert_eq!(deferred.holds[0].phase, HoldPhase::Deferred);
    assert_eq!(deferred.holds[0].reason, HoldReason::Unavailable);
    assert_eq!(deferred.holds[0].first_held_at, first.first_held_at);
    assert_eq!(
        deferred.holds[0].adapter_error_class,
        Some(AdapterFailureClass::Unavailable)
    );
}

#[test]
fn completion_preserves_other_holds_and_cancellation_is_reported_once() {
    let (sandbox, _) = super::runtime_authority_fixture();
    let mut other = sandbox.clone();
    other.id = layer2_core::SandboxId("another-sandbox".into());
    other.runtime = None;
    other.lifecycle.home = None;
    let holds = BindingHolds::default();
    holds.enable_diagnostics();

    let completed = holds.begin(&sandbox, &[]).unwrap();
    let cancelled = holds.begin(&other, &[]).unwrap();
    drop(cancelled);
    completed.complete();

    assert!(!holds.contains(sandbox.id.as_str()));
    assert!(holds.contains(other.id.as_str()));
    let report = holds.sample();
    assert_eq!(report.holds.len(), 1);
    assert_eq!(report.holds[0].sandbox_id, other.id);
    assert_eq!(report.holds[0].reason, HoldReason::Cancelled);
    assert_eq!(report.holds[0].attempts, 1);

    holds.begin(&sandbox, &[]).unwrap().refused();
    let report = holds.sample();
    assert!(report
        .holds
        .iter()
        .any(|hold| hold.sandbox_id == sandbox.id && hold.reason == HoldReason::Refused));
}

#[test]
fn diagnostic_owner_preserves_exact_length_and_control_policy() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    for (owner, accepted) in [
        ("a".repeat(512), true),
        ("a".repeat(513), false),
        ("é".repeat(256), true),
        ("é".repeat(257), false),
        ("a\u{85}".into(), false),
        (String::new(), false),
    ] {
        sandbox.owner = layer2_core::SubjectId(owner);
        let holds = BindingHolds::default();
        holds.enable_diagnostics();
        holds.begin(&sandbox, &[]).unwrap().raced();
        let sample = holds.sample();
        assert_eq!(sample.truncated, !accepted);
        if accepted {
            assert_eq!(sample.holds.len(), 1);
            assert_eq!(sample.holds[0].owner, sandbox.owner);
        } else {
            assert!(sample.holds.is_empty());
        }
    }
}
