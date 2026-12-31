use cma_agent_manager::{
    background::BackgroundBudget,
    config::{
        account_deletion,
        feature_switches::with_bundle,
        features::FeatureFlags,
        home_backup::HomeBackupConfig,
        launch::{launch_allowance, LaunchAllowance},
        runtime_migration::RuntimeMigrationConfig,
        usage_cursors,
    },
    dependency_failure, failure_within_restart_window, inventory_route, next_backoff,
    readiness_failure, restart_backoff, restart_delay,
    runtime_migration::FileRuntimeMigrationAuthority,
    select_migration_entry, within_startup_grace, worker_is_available,
    worker_supervision::{discover, spawn, Activity},
    MAX_CHECK_AGE_SECONDS, RESTART_WINDOW_SECONDS,
};
use http::{Method, Request};
use layer2_core::sandbox::{
    store::{
        runtime_migration_now_ms, RuntimeActivityCoverage, RuntimeActivityDesktop,
        RuntimeActivityObservation, RuntimeActivityRecord, RuntimeActivitySnapshot,
        RuntimeActivitySourceContext, RuntimeActivityVector, RuntimeActivityWatermark,
        RuntimeMigrationClearance, SandboxRuntimeActivityObservationStore, SandboxStoreError,
    },
    RuntimeActivityStatus, RuntimeActivityVerifier, RuntimeMigrationAuthority,
    RuntimeMigrationBundle, RuntimeMigrationPolicy, RuntimeMigrationTarget,
};
use layer2_core::trigger_domain::LaunchAdmissionPolicy;
use layer2_core::SandboxId;
use std::{
    collections::VecDeque,
    future::{pending, poll_fn, Future},
    path::PathBuf,
    sync::{Arc, Mutex},
    task::Poll,
    time::Duration,
};
use tokio::sync::{oneshot, watch};

#[test]
fn account_erasure_readers_preserve_defaults_and_refusals() {
    fn lookup(
        key: &'static str,
        value: Option<&str>,
    ) -> impl FnMut(&str) -> Result<Option<String>, String> {
        let value = value.map(str::to_owned);
        move |actual| {
            assert_eq!(actual, key);
            Ok(value.clone())
        }
    }

    let readers = [
        (
            "CHRONO_ACCOUNT_DELETION_ENABLED",
            account_deletion::enabled as fn(&mut _) -> _,
        ),
        (
            "CHRONO_ERASURE_RETAIN_LEGAL_CONSENTS",
            account_deletion::retain_legal_consents,
        ),
        (
            "CHRONO_ERASURE_SANDBOX_CLAIMS",
            account_deletion::sandbox_claims,
        ),
    ];
    for (key, reader) in readers {
        for (value, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
            assert_eq!(reader(&mut lookup(key, value)), Ok(expected));
        }
        for invalid in ["", "TRUE", " true"] {
            assert_eq!(
                reader(&mut lookup(key, Some(invalid))),
                Err(format!("{key} must be true or false")),
            );
        }
    }

    const DRAIN: &str = "CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS";
    for (value, seconds) in [(None, 120), (Some("120"), 120), (Some("86400"), 86400)] {
        assert_eq!(
            account_deletion::transaction_drain(&mut lookup(DRAIN, value)),
            Ok(seconds)
        );
    }
    for invalid in ["", "119", "86401", "0120", "+120", "120 ", "１２0"] {
        assert_eq!(
            account_deletion::transaction_drain(&mut lookup(DRAIN, Some(invalid))),
            Err(
                "CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS must be an integer in 120..86400"
                    .into()
            ),
        );
    }
    assert_eq!(
        account_deletion::transaction_drain(&mut |_| Err("lookup failed".into())),
        Err("lookup failed".into())
    );
}

#[test]
fn reservations_leave_one_shared_slot_until_a_lane_drops() {
    let budget = BackgroundBudget::with_concurrency(4);
    assert!(budget.reserve(0).is_none());
    let first = budget.reserve(1).unwrap();
    let second = budget.reserve(2).unwrap();
    assert!(budget.reserve(1).is_none());
    drop(first);

    let replacement = budget.reserve(1).unwrap();
    assert!(budget.reserve(1).is_none());
    drop(second);

    let two_slots = budget.reserve(2).unwrap();
    assert!(budget.reserve(1).is_none());
    drop((replacement, two_slots));
    assert!(budget.reserve(3).is_some());
}

fn route(method: Method, uri: &str) -> Option<&'static str> {
    let request = Request::builder().method(method).uri(uri).body(()).unwrap();
    inventory_route(&request)
}

#[test]
fn public_inventory_route_matches_exact_methods_paths_and_query_forms() {
    for (method, uri, expected) in [
        (Method::GET, "/api/v1/agents", Some("/api/v1/agents")),
        (Method::HEAD, "/api/v1/agents", Some("/api/v1/agents")),
        (
            Method::GET,
            "/api/v1/agents/provenance",
            Some("/api/v1/agents/provenance"),
        ),
        (
            Method::HEAD,
            "/api/v1/agents/provenance?limit=50",
            Some("/api/v1/agents/provenance"),
        ),
        (Method::GET, "/api/v1/sandboxes", Some("/api/v1/sandboxes")),
        (
            Method::HEAD,
            "/api/v1/sandboxes?limit=100&exclude_retired=true",
            Some("/api/v1/sandboxes"),
        ),
        (Method::POST, "/api/v1/agents", None),
        (Method::DELETE, "/api/v1/sandboxes", None),
        (Method::OPTIONS, "/api/v1/sandboxes", None),
        (Method::from_bytes(b"get").unwrap(), "/api/v1/agents", None),
        (
            Method::from_bytes(b"Head").unwrap(),
            "/api/v1/agents/provenance",
            None,
        ),
        (Method::GET, "/api/v1/agents/", None),
        (Method::GET, "/api/v1/agents/agt_fixture", None),
        (Method::HEAD, "/api/v1/sandboxes/sbx_fixture", None),
        (Method::GET, "/api/v1/Agents", None),
        (Method::GET, "/api/v1/%61gents", None),
        (
            Method::GET,
            "/api/v1/sandboxes?path=/api/v1/agents",
            Some("/api/v1/sandboxes"),
        ),
        (
            Method::HEAD,
            "https://fixture.example/api/v1/agents?limit=1",
            Some("/api/v1/agents"),
        ),
    ] {
        assert_eq!(route(method, uri), expected, "{uri}");
    }
}

#[test]
fn readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure() {
    assert_eq!(MAX_CHECK_AGE_SECONDS, 5);
    assert_eq!(dependency_failure(None, None), Some("pending"));
    assert_eq!(dependency_failure(Some(4_999_999_999), None), None);
    assert_eq!(
        dependency_failure(Some(4_999_999_999), Some("deadline")),
        Some("deadline"),
    );
    assert_eq!(
        dependency_failure(Some(5_000_000_000), Some("deadline")),
        Some("stale"),
    );
    assert_eq!(readiness_failure(false, true), None);
    assert_eq!(readiness_failure(false, false), Some("workers"));
    assert_eq!(readiness_failure(true, true), Some("store"));
    assert_eq!(readiness_failure(true, false), Some("store"));
    assert!(worker_is_available(false, "suspected_stall"));
    assert!(worker_is_available(true, "running"));
    assert!(!worker_is_available(true, "starting"));
    assert!(within_startup_grace(4_999_999_999));
    assert!(!within_startup_grace(5_000_000_000));
}

#[test]
fn restart_backoff_is_limited_at_the_fifth_failure() {
    assert_eq!(RESTART_WINDOW_SECONDS, 60);
    assert_eq!(restart_delay(4, 8), ("backoff", 8));
    assert_eq!(restart_delay(5, 8), ("restart_limited", 60));
    assert_eq!(restart_delay(6, 16), ("restart_limited", 60));
    assert_eq!([1, 2, 4, 8, 16].map(next_backoff), [2, 4, 8, 16, 16]);
    assert_eq!(next_backoff(u64::MAX), 16);
    assert!(failure_within_restart_window(59_999_999_999));
    assert!(!failure_within_restart_window(60_000_000_000));
    assert_eq!(restart_backoff(0, 16), 1);
    assert_eq!(restart_backoff(1, 16), 16);
}

#[tokio::test(start_paused = true)]
async fn a_late_discovery_marks_unavailable_before_the_scheduling_deadline() {
    let activity = Activity::new("watchdog-boundary", true);
    let (stop, signal) = watch::channel(false);
    let (started, running) = oneshot::channel();
    let supervisor = spawn(
        Some(started),
        activity.clone(),
        signal,
        |started, activity, _| {
            Box::pin(async move {
                activity.scheduled();
                activity.waiting(Duration::from_secs(8), "read-only discovery");
                started.take().expect("first attempt").send(()).unwrap();
                pending().await
            })
        },
        |_| Box::pin(async {}),
    );
    running.await.unwrap();
    // Leave the discovery future unpolled after registration so its timeout
    // cannot clear the observation before the watchdog sees the late read.
    let mut discovery = Box::pin(discover(
        Some(activity.clone()),
        pending::<Result<(), ()>>(),
        (),
    ));
    poll_fn(|cx| {
        assert!(discovery.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;

    tokio::time::advance(Duration::from_millis(5_999)).await;
    assert!(activity.snapshot().available());
    tokio::time::advance(Duration::from_millis(1)).await;
    for _ in 0..30 {
        tokio::task::yield_now().await;
    }
    assert_eq!(activity.snapshot().state, "suspected_stall");
    assert!(!activity.snapshot().available());
    drop(discovery);

    tokio::time::advance(Duration::from_millis(6_999)).await;
    assert_eq!(activity.snapshot().state, "suspected_stall");
    tokio::time::advance(Duration::from_millis(1)).await;
    for _ in 0..30 {
        tokio::task::yield_now().await;
    }
    assert_eq!(activity.snapshot().state, "backoff");
    stop.send(true).unwrap();
    supervisor.await.unwrap();
    assert_eq!(activity.snapshot().state, "stopped");
}

#[test]
fn startup_usage_cursor_requirements_report_the_first_refusal() {
    assert_eq!(usage_cursors::validate(false, false, false), Ok(()));
    assert_eq!(usage_cursors::validate(true, true, true), Ok(()));
    assert_eq!(
        usage_cursors::validate(false, true, true).unwrap_err(),
        "CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED requires CHRONO_USAGE_SIGNED_CURSORS_ENABLED",
    );
    assert_eq!(
        usage_cursors::validate(false, false, true).unwrap_err(),
        "CHRONO_USAGE_STRICT_CURSORS_ENABLED requires CHRONO_USAGE_SIGNED_CURSORS_ENABLED",
    );
}

#[test]
fn startup_home_backup_preserves_defaults_and_refusal_order() {
    let defaults = HomeBackupConfig::from_lookup(&mut |_| Ok(None), false).unwrap();
    assert_eq!(defaults.snapshot_class, None);
    assert_eq!(defaults.interval_seconds, 1800);
    assert_eq!(defaults.max_in_flight, 2);
    let mut invalid = |key: &str| {
        Ok(match key {
            "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS" => Some("Not.a.dns.label".into()),
            "CHRONO_HOME_BACKUP_INTERVAL_SECONDS" => Some("0".into()),
            "CHRONO_HOME_BACKUP_MAX_IN_FLIGHT" => Some("0".into()),
            _ => None,
        })
    };
    assert_eq!(
        HomeBackupConfig::from_lookup(&mut invalid, true).unwrap_err(),
        "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS must be a DNS subdomain",
    );
    assert_eq!(
        HomeBackupConfig::from_lookup(&mut |_| Ok(None), true).unwrap_err(),
        "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS is required when home backup is enabled",
    );
    let with_class = |snapshot_class: &str| {
        HomeBackupConfig::from_lookup(
            &mut |key| {
                Ok((key == "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS").then(|| snapshot_class.into()))
            },
            false,
        )
    };
    let long_label = "a".repeat(63);
    let subdomain = |last: usize| {
        format!(
            "{long_label}.{long_label}.{long_label}.{}",
            "a".repeat(last)
        )
    };
    for class in ["a-2.fixture".to_owned(), long_label.clone(), subdomain(61)] {
        assert_eq!(
            with_class(&class).unwrap().snapshot_class.as_deref(),
            Some(class.as_str()),
        );
    }
    for class in [
        "-a".to_owned(),
        "a-".into(),
        ".a".into(),
        "a.".into(),
        "a..b".into(),
        "A".into(),
        "é".into(),
        "a".repeat(64),
        subdomain(62),
    ] {
        assert_eq!(
            with_class(&class).unwrap_err(),
            "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS must be a DNS subdomain",
        );
    }
}

#[test]
fn feature_bundles_report_empty_unknown_invalid_and_duplicate_entries() {
    const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
    const MODE: &str = "CHRONO_V2_UI_TRANSPORT_ENABLED";
    let read = |raw: &str| {
        let raw = raw.to_owned();
        with_bundle(
            move |key| Ok((key == BUNDLE).then(|| raw.clone())),
            [BUNDLE.to_owned()],
        )
    };
    assert_eq!(read(" \n\t").ok().unwrap()(MODE), Ok(None));
    let accepted = " CHRONO_V2_UI_TRANSPORT_ENABLED = false ";
    assert_eq!(read(accepted).ok().unwrap()(MODE), Ok(Some("false".into())));
    let subject = r#"CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT="α=β,γ""#;
    assert_eq!(
        read(subject).ok().unwrap()("CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT"),
        Ok(Some("α=β,γ".into())),
    );
    let mut after_json = read(&format!("{subject}\u{2003}, {MODE} = \ttrue")).ok().unwrap();
    assert_eq!(after_json(MODE), Ok(Some("true".into())));
    assert_eq!(
        read(&format!("{subject}\u{2003}{MODE}=true")).err().as_deref(),
        Some("CHRONO_FEATURE_SWITCHES entry 1 must use a JSON string value for CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT"),
    );
    for (raw, error) in [
        (
            "CHRONO_FIXTURE_UNKNOWN=false",
            "CHRONO_FEATURE_SWITCHES entry 1 has an unsupported switch",
        ),
        (
            "CHRONO_V2_UI_TRANSPORT_ENABLED=",
            "CHRONO_FEATURE_SWITCHES entry 1 must set CHRONO_V2_UI_TRANSPORT_ENABLED to true or false",
        ),
        (
            "CHRONO_V2_UI_TRANSPORT_ENABLED=false,CHRONO_V2_UI_TRANSPORT_ENABLED=true",
            "CHRONO_FEATURE_SWITCHES entry 2 repeats CHRONO_V2_UI_TRANSPORT_ENABLED",
        ),
        (
            "unpaired,CHRONO_V2_UI_TRANSPORT_ENABLED=true",
            "CHRONO_FEATURE_SWITCHES entry 1 must be a key=value pair",
        ),
        (
            "CHRONO_V2_UI_TRANSPORT_ENABLED=true,",
            "CHRONO_FEATURE_SWITCHES entry 2 must be a key=value pair",
        ),
    ] {
        assert_eq!(read(raw).err().as_deref(), Some(error));
    }
    assert_eq!(
        read(&" ".repeat(16_385)).err().as_deref(),
        Some("CHRONO_FEATURE_SWITCHES exceeds 16384 bytes"),
    );
}

#[test]
fn migration_entry_selection_preserves_the_first_exact_match() {
    assert_eq!(select_migration_entry(&[], "sbx_requested"), None);
    let candidates = [
        ("sbx_other", None),
        ("sbx_requested", Some("first-reference")),
        ("sbx_requested", Some("other-reference")),
    ];
    assert_eq!(
        select_migration_entry(&candidates, "sbx_requested"),
        Some((1, Some("first-reference")))
    );
    assert_eq!(
        select_migration_entry(&candidates, "sbx_other"),
        Some((0, None))
    );
    assert_eq!(select_migration_entry(&candidates, "sbx_request"), None);
}

#[test]
fn runtime_migration_requires_paired_publication_paths() {
    let settings = |activation: Option<&str>, bundle: Option<&str>| {
        RuntimeMigrationConfig::from_lookup(&mut |key| {
            Ok(match key {
                "CHRONO_RUNTIME_MIGRATION_ENABLED" => activation.map(str::to_owned),
                "CHRONO_RUNTIME_MIGRATION_BUNDLE_FILE" => bundle.map(str::to_owned),
                _ => None,
            })
        })
    };
    assert_eq!(
        settings(None, None).unwrap(),
        RuntimeMigrationConfig::default()
    );
    assert_eq!(
        settings(Some("false"), Some("")).unwrap(),
        RuntimeMigrationConfig::default()
    );
    assert_eq!(
        settings(Some("true"), Some("bundle")).unwrap_err(),
        "runtime migration activation requires policy and bundle publication paths"
    );
    assert_eq!(
        settings(Some("false"), Some("bundle")).unwrap_err(),
        "runtime migration policy and bundle paths must be configured together"
    );
    assert_eq!(
        settings(Some("TRUE"), None).unwrap_err(),
        "CHRONO_RUNTIME_MIGRATION_ENABLED must be true or false"
    );

    let file = tempfile::NamedTempFile::new().unwrap();
    let policy = RuntimeMigrationPolicy {
        schema_version: 1,
        policy_id: "fixture-policy".into(),
        deployment_id: "fixture-deployment".into(),
        scoped_sandboxes: vec![SandboxId::generate()],
        targets: vec![RuntimeMigrationTarget {
            repository: "registry.example/runtime".into(),
            image: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
        }],
        qualified_sources: vec![],
    };
    std::fs::write(file.path(), serde_json::to_vec(&policy).unwrap()).unwrap();
    let enabled = RuntimeMigrationConfig::from_lookup(&mut |key| {
        Ok(match key {
            "CHRONO_RUNTIME_MIGRATION_ENABLED" => Some("true".into()),
            "CHRONO_RUNTIME_MIGRATION_POLICY_FILE" => Some(file.path().to_str().unwrap().into()),
            "CHRONO_RUNTIME_MIGRATION_BUNDLE_FILE" => Some("bundle".into()),
            _ => None,
        })
    })
    .unwrap();
    assert!(enabled.enabled);
    assert_eq!(enabled.policy, Some(policy));
    assert_eq!(enabled.bundle_path, Some(PathBuf::from("bundle")));
}

struct NeverObserve;

#[async_trait::async_trait]
impl SandboxRuntimeActivityObservationStore for NeverObserve {
    async fn observe_runtime_activity(
        &self,
        _: &SandboxId,
        _: &RuntimeActivitySourceContext,
    ) -> Result<RuntimeActivityObservation, SandboxStoreError> {
        panic!("an unavailable bundle cannot authorize an observation");
    }
}

struct RuntimeObservations(Mutex<VecDeque<RuntimeActivitySnapshot>>);

#[async_trait::async_trait]
impl SandboxRuntimeActivityObservationStore for RuntimeObservations {
    async fn observe_runtime_activity(
        &self,
        id: &SandboxId,
        context: &RuntimeActivitySourceContext,
    ) -> Result<RuntimeActivityObservation, SandboxStoreError> {
        let snapshot = self
            .0
            .lock()
            .unwrap()
            .pop_front()
            .expect("fixture snapshot");
        assert_eq!(id, &snapshot.vector.sandbox_id);
        assert_eq!(context, &snapshot.source);
        Ok(RuntimeActivityObservation::Snapshot(Box::new(snapshot)))
    }
}

#[tokio::test]
async fn migration_authority_retains_its_policy_on_bundle_refusal() {
    let policy = RuntimeMigrationPolicy {
        schema_version: 1,
        policy_id: "retained-policy".into(),
        deployment_id: "fixture-deployment".into(),
        scoped_sandboxes: vec![],
        targets: vec![],
        qualified_sources: vec![],
    };
    let verifier = RuntimeActivityVerifier::new(Arc::new(NeverObserve), None, vec![]);
    let authority =
        FileRuntimeMigrationAuthority::new(policy.clone(), PathBuf::new(), Arc::new(verifier));
    assert_eq!(authority.policy(), &policy);
    assert!(matches!(
        authority.resolve(&SandboxId::generate()).await,
        Err(SandboxStoreError::Unavailable(message)) if message == "runtime migration bundle unavailable"
    ));
    assert_eq!(authority.policy(), &policy);
}

#[tokio::test]
async fn migration_authority_reloads_the_bundle_and_validates_the_selected_entry() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let id = SandboxId::generate();
    let absent = SandboxId::generate();
    let repository = "registry.example/runtime";
    let image = |character: &str| format!("{repository}@sha256:{}", character.repeat(64));
    let now = runtime_migration_now_ms().unwrap();
    let source = RuntimeActivitySourceContext {
        source_id: "fixture-source".into(),
        adapter_version: "1".into(),
        policy_id: "configured-policy".into(),
        producer_id: "fixture-producer".into(),
        database_id: "fixture-database".into(),
        api_image: "fixture-api".into(),
        source_revision: "fixture-revision".into(),
        process_incarnation: "fixture-process".into(),
        serving_processes: 1,
        replica_mode: false,
        clock_uncertainty_ms: 0,
        coverage: RuntimeActivityCoverage::MemoryFixtureV1,
    };
    let snapshot = |at, increment| RuntimeActivitySnapshot {
        source: source.clone(),
        capture_started_at_ms: at,
        capture_completed_at_ms: at,
        watermark: RuntimeActivityWatermark {
            seconds: 1,
            increment,
        },
        storage_incarnation: "fixture-storage".into(),
        desktop: RuntimeActivityDesktop {
            process_incarnation: source.process_incarnation.clone(),
            tracking_incarnation: "fixture-tracker".into(),
            activity_epoch: 0,
            opening_or_open: 0,
        },
        vector: RuntimeActivityVector {
            sandbox_id: id.clone(),
            sandbox: RuntimeActivityRecord {
                id: id.to_string(),
                metadata_sha256: "a".repeat(64),
                revision: Some(3),
                last_seq: Some(0),
                counters: Default::default(),
                active: false,
            },
            workspaces: vec![],
            agents: vec![],
            command_orders: vec![],
            commands: vec![],
            log_heads: vec![],
            log_tails: vec![],
            desktop_leases: vec![],
        },
    };
    let observations = RuntimeObservations(Mutex::new(VecDeque::from([
        snapshot(now - 900_000, 0),
        snapshot(now, 1),
    ])));
    let policy = RuntimeMigrationPolicy {
        schema_version: 1,
        policy_id: "configured-policy".into(),
        deployment_id: "fixture-deployment".into(),
        scoped_sandboxes: vec![id.clone(), absent.clone()],
        targets: vec![RuntimeMigrationTarget {
            repository: repository.into(),
            image: image("b"),
        }],
        qualified_sources: vec![source.clone()],
    };
    let verifier = Arc::new(RuntimeActivityVerifier::new(
        Arc::new(observations),
        Some(source.clone()),
        vec![id.clone(), absent.clone()],
    ));
    let authority =
        FileRuntimeMigrationAuthority::new(policy, file.path().to_owned(), verifier.clone());
    let mut bundle: RuntimeMigrationBundle = serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "policy_id": "configured-policy",
        "entries": [{
            "authority_id": "publication-1",
            "request_key": "migration-1",
            "identity": {
                "sandbox_id": id,
                "owner": "fixture-owner",
                "revision": 3,
                "profile_id": "fixture-profile",
                "profile_revision": 1,
                "profile_digest": "profile-digest",
                "home": {
                    "request": {
                        "volume_id": "fixture-home",
                        "sandbox_id": id,
                        "policy": {
                            "storage_class": "fixture-storage",
                            "capacity_gib": 1
                        }
                    },
                    "receipt": {
                        "volume_id": "fixture-home",
                        "request_sha256": "fixture-digest",
                        "storage_reference": "fixture-reference",
                        "storage_generation": "fixture-generation"
                    }
                },
                "runtime": null,
                "effective_image": image("a")
            },
            "target_image": image("b"),
            "custom_migration": null,
            "clearance": {"kind": "paused"},
            "issued_at_ms": now,
            "expires_at_ms": now + 30_000
        }]
    }))
    .unwrap();
    let publish = |bundle: &RuntimeMigrationBundle| {
        std::fs::write(file.path(), serde_json::to_vec(bundle).unwrap()).unwrap();
    };
    publish(&bundle);
    let selected = authority.resolve(&id).await.unwrap();
    assert_eq!(selected.identity.sandbox_id, id);
    assert_eq!(selected.authority_id, "publication-1");
    assert_eq!(selected.request_key, "migration-1");
    assert_eq!(selected.target_image, image("b"));
    assert_eq!(selected.clearance, RuntimeMigrationClearance::Paused);
    assert!(matches!(
        authority.resolve(&absent).await,
        Err(SandboxStoreError::Conflict)
    ));

    let mut padded = serde_json::to_vec(&bundle).unwrap();
    padded.resize(4_194_304, b' ');
    std::fs::write(file.path(), &padded).unwrap();
    assert_eq!(authority.resolve(&id).await.unwrap(), selected);
    padded.push(b' ');
    std::fs::write(file.path(), &padded).unwrap();
    assert!(matches!(
        authority.resolve(&id).await,
        Err(SandboxStoreError::InvalidTransaction(
            "runtime migration authority is invalid"
        ))
    ));

    bundle.entries[0].observation_reference = Some("unpublished-proof".into());
    publish(&bundle);
    assert!(matches!(
        authority.resolve(&id).await,
        Err(SandboxStoreError::Conflict)
    ));

    assert!(matches!(
        verifier.observe(&id).await.unwrap(),
        RuntimeActivityStatus::Observing
    ));
    let RuntimeActivityStatus::Quiet { proof_reference } = verifier.observe(&id).await.unwrap()
    else {
        panic!("the two fixture observations span the quiet window")
    };
    let mut other_entry = bundle.entries[0].clone();
    other_entry.identity.sandbox_id = absent.clone();
    other_entry.identity.home.request.sandbox_id = absent.to_string();
    other_entry.authority_id = "publication-2".into();
    other_entry.observation_reference = None;
    bundle.entries.insert(0, other_entry);
    bundle.entries[1].observation_reference = None;
    publish(&bundle);
    assert_eq!(authority.resolve(&id).await.unwrap(), selected);
    assert_eq!(
        authority.resolve(&absent).await.unwrap().identity.sandbox_id,
        absent
    );

    bundle.entries[1].observation_reference = Some("wrong-reference-for-this-sandbox".into());
    publish(&bundle);
    assert!(matches!(
        authority.resolve(&id).await,
        Err(SandboxStoreError::Conflict)
    ));

    bundle.entries[1].observation_reference = Some(proof_reference.clone());
    bundle.entries[0].observation_reference = Some(proof_reference);
    publish(&bundle);
    let observed = authority.resolve(&id).await.unwrap();
    assert_eq!(observed.identity.sandbox_id, id);
    assert_eq!(observed.observation_reference, None);
    let RuntimeMigrationClearance::Observed { proof } = observed.clearance else {
        panic!("the selected entry must carry its server-owned proof")
    };
    assert_eq!(proof.initial, snapshot(now - 900_000, 0));
    assert_eq!(proof.final_observation, snapshot(now, 1));
    assert!(matches!(
        authority.resolve(&absent).await,
        Err(SandboxStoreError::Conflict)
    ));

    bundle.entries[1].expires_at_ms = now - 1;
    publish(&bundle);
    assert!(matches!(
        authority.resolve(&id).await,
        Err(SandboxStoreError::InvalidTransaction(
            "runtime migration authority is invalid"
        ))
    ));
}

#[test]
fn launch_allowance_uses_the_operator_setting() {
    for raw in ["TRUE", "", "1", " true "] {
        let error = FeatureFlags::from_lookup(&mut |key| {
            Ok((key == "CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED").then(|| raw.to_owned()))
        })
        .err()
        .unwrap();
        assert_eq!(
            error,
            "CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED must be true or false"
        );
    }
    assert_eq!(launch_allowance(false), LaunchAllowance::Baseline);
    assert_eq!(launch_allowance(true), LaunchAllowance::Visitor);
    for (value, expected) in [
        (None, LaunchAdmissionPolicy::Baseline),
        (Some("false"), LaunchAdmissionPolicy::Baseline),
        (Some("true"), LaunchAdmissionPolicy::VisitorAllowance),
    ] {
        let flags = FeatureFlags::from_lookup(&mut |key| {
            Ok(value
                .filter(|_| key == "CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED")
                .map(str::to_owned))
        })
        .unwrap();
        assert_eq!(flags.launch_admission_policy(), expected);
    }
}

#[path = "cases/background_boundary.rs"]
mod background_boundary;
#[path = "cases/startup_boundary.rs"]
mod startup_boundary;
#[path = "cases/oauth_boundary.rs"]
mod oauth_boundary;
mod producer_token {
    pub use cma_agent_manager::producer_token::{oauth, ProducerScope};
}

#[path = "cases/access_boundary.rs"]
mod access_boundary;
#[path = "cases/scalar_boundary.rs"]
mod scalar_boundary;
#[path = "cases/observation_boundary.rs"]
mod observation_boundary;

#[path = "cases/process_config_boundary.rs"]
mod process_config_boundary;

#[path = "cases/domain_config_boundary.rs"]
mod domain_config_boundary;

#[path = "cases/startup_timing_boundary.rs"]
mod startup_timing_boundary;
