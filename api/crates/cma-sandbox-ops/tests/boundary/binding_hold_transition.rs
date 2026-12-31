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
    assert!(retrying.holds[0].retry_not_before.is_none());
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

#[test]
fn diagnostic_sample_caps_input_before_filtering() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let holds = BindingHolds::default();
    holds.enable_diagnostics();
    sandbox.id = layer2_core::SandboxId("zz-observed".into());
    holds.begin(&sandbox, &[]).unwrap().raced();

    let mut pending = Vec::new();
    for index in 0..64 {
        sandbox.id = layer2_core::SandboxId(format!("a-{index:02}"));
        pending.push(holds.begin(&sandbox, &[]).unwrap());
    }
    let capped = holds.sample();
    assert!(capped.truncated);
    assert!(capped.holds.is_empty());

    pending.pop().unwrap().complete();
    let exact = holds.sample();
    assert!(!exact.truncated);
    assert_eq!(exact.holds.len(), 1);
    assert_eq!(exact.holds[0].sandbox_id.as_str(), "zz-observed");
    assert_eq!(exact.holds[0].reason, HoldReason::Raced);
    assert_eq!(exact.holds[0].phase, HoldPhase::Deferred);
    assert!(exact.holds[0].retry_not_before.is_some());
    while let Some(attempt) = pending.pop() {
        attempt.complete();
    }

    sandbox.id = layer2_core::SandboxId("a-\u{80}-malformed".into());
    holds.begin(&sandbox, &[]).unwrap().raced();
    let invalid = holds.sample();
    assert!(invalid.truncated);
    assert_eq!(invalid.holds.len(), 1);
    assert_eq!(invalid.holds[0].sandbox_id.as_str(), "zz-observed");
}

#[test]
fn report_samples_policy_once_and_emits_exact_counts() {
    use std::io::{self, Write};
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    };

    #[derive(Clone, Default)]
    struct Events(Arc<Mutex<Vec<u8>>>);

    impl Write for Events {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let (mut sandbox, _) = super::runtime_authority_fixture();
    let holds = BindingHolds::default();
    holds.set_metrics(true);
    for (id, reason) in [
        ("first-conflict", "conflict"),
        ("only-cancelled", "cancelled"),
        ("second-conflict", "conflict"),
        ("unknown-reason", "unrecognized"),
    ] {
        sandbox.id = layer2_core::SandboxId(id.into());
        drop(holds.begin(&sandbox, &[]).unwrap());
        holds.failed(&sandbox.id, reason);
    }
    let gauges = super::outbox_metrics::Recording::default();
    metrics::with_local_recorder(&gauges, || drop(holds.report_on_drop()));
    let enabled = Arc::new(AtomicBool::new(false));
    let sampled = Arc::new(AtomicUsize::new(0));
    holds.install_policy(Arc::new({
        let enabled = Arc::clone(&enabled);
        let sampled = Arc::clone(&sampled);
        move || {
            sampled.fetch_add(1, Ordering::Relaxed);
            enabled.load(Ordering::Relaxed)
        }
    }));
    let events = Events::default();
    let writer = events.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        metrics::with_local_recorder(&gauges, || drop(holds.report_on_drop()));
    });
    assert_eq!(sampled.load(Ordering::Relaxed), 1);
    enabled.store(true, Ordering::Relaxed);
    holds.set_metrics(false);
    metrics::with_local_recorder(&gauges, || drop(holds.report_on_drop()));
    assert_eq!(sampled.load(Ordering::Relaxed), 2);

    let calls = gauges.0.lock().unwrap();
    let names: Vec<_> = calls
        .iter()
        .map(|(key, value)| (key.name(), *value))
        .collect();
    assert_eq!(
        names,
        [
            ("cma_sandbox_binding_holds_metrics_available", 1.0),
            ("cma_sandbox_binding_holds_local", 4.0),
            ("cma_sandbox_binding_holds_metrics_available", 0.0),
            ("cma_sandbox_binding_holds_metrics_available", 1.0),
            ("cma_sandbox_binding_holds_local", 4.0),
        ]
    );

    let output = events.0.lock().unwrap();
    let events: Vec<_> = std::str::from_utf8(&output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["fields"]["reason"], "cancelled");
    assert_eq!(events[0]["fields"]["held_bindings"], 1);
    assert_eq!(events[1]["fields"]["reason"], "conflict");
    assert_eq!(events[1]["fields"]["held_bindings"], 2);
    assert_eq!(
        events[2]["fields"]["message"],
        "sandbox binding hold summary"
    );
    assert_eq!(events[2]["fields"]["held_bindings"], 4);
}

#[test]
fn only_exact_held_resource_aliases_remain_protected() {
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (first, _) = super::runtime_authority_fixture();
    let mut second = first.clone();
    second.id = layer2_core::SandboxId("second-held".into());
    second.runtime.as_mut().unwrap().runtime_id = "second-runtime".into();
    let attachment = super::home_retirement::attachment();
    let mut claim = attachment
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .clone();
    claim.uid = "second-claim".into();
    second.lifecycle.home = Some(Box::new(SandboxHome {
        request: attachment.request.clone(),
        receipt: Some(attachment.receipt.clone()),
        released: false,
        native_pool: Some(Box::new(SandboxNativePool {
            request: claim.request.clone(),
            claim: Some(claim.clone()),
            cleanup: None,
            cleaned: false,
        })),
    }));
    let holds = BindingHolds::default();
    let retained_first = holds.begin(&first, &[]).unwrap();
    let retained_second = holds.begin(&second, &[]).unwrap();
    let runtime = RuntimeObservation {
        sandbox_id: "outside".into(),
        generation: 10,
        handle: RuntimeHandle::new("second-runtime"),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    let mut home = attachment;
    home.request.sandbox_id = "outside".into();
    home.request.volume_id = "outside-volume".into();
    home.receipt.native_authority = None;
    claim.request.home.sandbox_id = "outside".into();
    claim.request.home.volume_id = "outside-volume".into();
    assert!(holds.protects_runtime(&runtime));
    assert!(holds.protects_home(&home));
    assert!(holds.protects_claim(&claim));

    retained_second.complete();
    assert!(!holds.protects_runtime(&runtime));
    assert!(!holds.protects_home(&home));
    assert!(!holds.protects_claim(&claim));
    assert!(holds.contains(first.id.as_str()));
    retained_first.complete();
}
