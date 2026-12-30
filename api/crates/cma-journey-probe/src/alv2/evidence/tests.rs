use super::*;
use serde_json::json;

pub(crate) fn id(value: &str) -> Id {
    Id::new(value).unwrap()
}
pub(crate) fn ns(value: u128) -> Ns {
    Ns::new(value).unwrap()
}
pub(crate) fn uint(value: u64) -> UInt {
    UInt::new(value).unwrap()
}
pub(crate) fn artifact(value: &str) -> Artifact {
    Artifact {
        path: format!("artifacts/{value}.json"),
        sha256: digest(value.as_bytes()),
        locator: Some(id(value)),
    }
}
pub(crate) fn clock(value: &str, source: Source) -> Clock {
    Clock {
        id: id(value),
        source,
        incarnation_ref: id(value),
        resolution_ns: ns(1),
        alignment_error_ns: ns(1),
        calibration_ref: artifact(value),
    }
}
pub(crate) fn stamp(clock: &str, utc: &str, mono: Option<u128>, uncertainty: u128) -> Stamp {
    Stamp {
        clock_id: id(clock),
        utc: Utc::new(utc).unwrap(),
        mono_ns: mono.map(ns),
        uncertainty_ns: ns(uncertainty),
    }
}
pub(crate) fn witness(value: &str, source: Source) -> Witness {
    Witness {
        source,
        source_ref: id(value),
        at: stamp(value, "2026-01-01T00:00:00Z", Some(100), 1),
        artifact: artifact(value),
    }
}

pub(crate) fn manifest() -> Manifest {
    let candidate = Commit::new("a".repeat(40)).unwrap();
    let images = [
        ImageRole::Am,
        ImageRole::JourneyProbe,
        ImageRole::RuntimeStandard,
        ImageRole::RuntimeDesktop,
    ]
    .into_iter()
    .enumerate()
    .map(|(i, role)| Image {
        role,
        digest: digest(&[i as u8]),
        source_commit: candidate.clone(),
        runtime_contract: if matches!(role, ImageRole::RuntimeStandard | ImageRole::RuntimeDesktop)
        {
            Some(uint(4))
        } else {
            None
        },
        witness: artifact(&format!("image-{i}")),
    })
    .collect::<Vec<_>>();
    let replicas = (0..3)
        .map(|i| Replica {
            r#ref: id(&format!("replica-{i}")),
            process_ref: id(&format!("process-{i}")),
            image_digest: images[0].digest.clone(),
            cpu_capacity_millicores: uint(1000),
            memory_limit_bytes: uint(1024),
            build_ref: artifact(&format!("replica-{i}")),
        })
        .collect::<Vec<_>>();
    Manifest {
        schema_version: SchemaVersion::Alv2K8sEvidenceV1,
        run_id: id("run"),
        purpose: Purpose::RowDiagnostic,
        lane: Lane::LocalCmaV2,
        candidate_commit: candidate.clone(),
        runner_sha: candidate,
        producer_ref: id("runner"),
        operator_ref: id("operator"),
        source_plan_sha256: digest(b"plan"),
        interface_plan_sha256: digest(b"interface"),
        rules_sha256: digest(b"rules"),
        seed: ns(1),
        operator_authorization_ref: artifact("authorization"),
        wave_approval_ref: artifact("approval"),
        preflight: Preflight {
            status: PreflightStatus::Ready,
            phase: CandidatePhase::CandidatePhase2,
            ready_path: ReadyPath::Readyz,
            mongo_replica_set: true,
            migration_ref: artifact("migration"),
            batch_renewal_override: Unset::Unset,
            runtime_contract: uint(4),
            operator_status_ref: artifact("status"),
            endpoint_refs: replicas.iter().map(|r| r.r#ref.clone()).collect(),
            lane_scope_ref: id("scope"),
            fixture_capacity_ref: artifact("capacity"),
        },
        images,
        replicas,
        clocks: vec![clock("runner", Source::Runner)],
        fixtures: vec![Fixture {
            fixture_id: id("fixture"),
            owner_ref: id("owner"),
            model_mode: ModelMode::Loopback,
            provider_ref: None,
            channel_mode: ChannelMode::None,
            warm_kind: WarmKind::Standard,
            owner_limit: Some(uint(3)),
            manifest_ref: artifact("fixture"),
        }],
        policy: Policy {
            nearest_rank: true,
            min_sla_attempts: uint(100),
            min_fault_trials: uint(3),
            min_live_realism_per_row: uint(1),
            cpu_basis: CpuBasis::CpuRequest,
            cpu_basis_approval: artifact("cpu"),
            memory_growth_limit_bps: uint(100),
            memory_slope_limit_bytes_per_hour: uint(1024),
            memory_policy_approval: artifact("memory"),
            clock_order_policy: ClockOrderPolicy::Conservative,
            deadline_interpretation_ref: None,
            cas_conflict_policy_ref: artifact("cas"),
        },
        cases: vec![PlanCase {
            case_id: id("case"),
            row_id: Row::Row811A,
            variant: id("warm_standard"),
            population: id("healthy"),
            class: CaseClass::Sla,
            fixture_id: id("fixture"),
            ordinal: uint(1),
            max_observation_ns: ns(1_000_000_000),
            expected_fault_kinds: vec![],
            scenario_offset_tolerance_ns: ns(1),
            max_observation_gap_ns: ns(10),
        }],
        started_utc: Utc::new("2026-01-01T00:00:00Z").unwrap(),
        monotonic_origin_ns: ns(0),
        namespaces: Namespaces {
            control: id("control"),
            sandbox: id("sandbox"),
        },
        mongo_db: id("database"),
        strict_redlines_ms: BTreeMap::new(),
    }
}

#[test]
fn manifest_schema_rejects_unknown_and_missing_fields() {
    let original = manifest();
    let mut value = serde_json::to_value(&original).unwrap();
    assert_eq!(
        decode::<Manifest>(&serde_json::to_vec(&value).unwrap()).unwrap(),
        original
    );
    value["preflight"]["extra"] = json!(true);
    assert!(decode::<Manifest>(&serde_json::to_vec(&value).unwrap()).is_err());
    value["preflight"].as_object_mut().unwrap().remove("extra");
    value["policy"]
        .as_object_mut()
        .unwrap()
        .remove("deadline_interpretation_ref");
    assert!(decode::<Manifest>(&serde_json::to_vec(&value).unwrap()).is_err());
    assert!(decode::<serde_json::Value>(br#"{"nested":{"x":1,"x":2}}"#).is_err());
    assert!(encoding::jsonl::<serde_json::Value>("samples.jsonl", b"{}\n\n").is_err());
}

#[test]
fn nanosecond_boundaries_preserve_exact_values() {
    let value = ns(9_007_199_254_740_993);
    let bytes = serde_json::to_vec(&value).unwrap();
    assert_eq!(bytes, br#""9007199254740993""#);
    assert_eq!(decode::<Ns>(&bytes).unwrap(), value);
    assert!(decode::<Ns>(b"9007199254740993").is_err());
    assert!(decode::<Ns>(br#""01""#).is_err());
    assert!(Ns::new(Ns::MAX + 1).is_err());
    let clocks = [clock("runner", Source::Runner)];
    let a = stamp("runner", "2026-01-01T00:00:00Z", Some(value.get()), 1);
    let b = stamp(
        "runner",
        "2026-01-01T00:00:00.000000001Z",
        Some(value.get() + 1),
        1,
    );
    assert_eq!(
        sample_latency(&a, &b, &clocks).unwrap(),
        Elapsed {
            lower_ns: 1,
            upper_ns: 1
        }
    );
}

#[test]
fn cross_clock_interval_and_causal_order() {
    let clocks = [clock("a", Source::Runner), clock("b", Source::Operator)];
    let a = stamp("a", "2026-01-01T00:00:00.000000005Z", Some(100), 3);
    let b = stamp("b", "2026-01-01T00:00:00.000000010Z", Some(1), 4);
    let elapsed = sample_latency(&a, &b, &clocks).unwrap();
    assert_eq!(
        elapsed,
        Elapsed {
            lower_ns: -2,
            upper_ns: 12
        }
    );
    assert_eq!(elapsed.strictly_ordered(), Verdict::Blocked);
    let c = stamp("b", "2026-01-01T00:00:00.000000020Z", Some(11), 4);
    assert_eq!(
        sample_latency(&a, &c, &clocks).unwrap().strictly_ordered(),
        Verdict::Pass
    );
    assert_eq!(
        sample_latency(&c, &a, &clocks).unwrap().strictly_ordered(),
        Verdict::Fail
    );
}

#[test]
fn frozen_bundle_preserves_failed_attempts_and_detects_duplicate_or_tampered_inputs() {
    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("source");
    let output = scratch.path().join("bundle");
    fs::create_dir(&source).unwrap();
    let mut manifest = manifest();
    populate_manifest_artifacts(&source, &mut manifest);
    let sink = EvidenceSink::create(&output, &manifest).unwrap();
    sink.import_manifest_artifacts(&source).unwrap();
    let before = fs::read(output.join("manifest.json")).unwrap();
    let case = &manifest.cases[0];
    let sample = sample_for_case(
        &manifest,
        sink.manifest_sha256(),
        case,
        id("sample"),
        &stamp("runner", "2026-01-01T00:00:00Z", Some(0), 1),
        Execution::Failed,
        id("fixture_failure"),
    )
    .unwrap();
    let result = OperationResult {
        sample,
        faults: vec![],
        reconciliation: vec![],
    };
    sink.append(&result).unwrap();
    assert!(sink.append(&result).is_err());
    let bundle = sink.finish().unwrap();
    assert_eq!(bundle.samples.len(), 1);
    assert_eq!(bundle.samples[0].execution, Execution::Failed);
    assert!(!bundle.samples[0].ok);
    assert_eq!(bundle.manifest_sha256, digest(&before));
    assert!(bundle.missing_cases().is_empty());
    assert_eq!(fs::read(output.join("manifest.json")).unwrap(), before);
    let target = output.join(&manifest.wave_approval_ref.path);
    fs::write(target, b"changed").unwrap();
    assert!(EvidenceBundle::read(&output).is_err());
}

#[test]
fn independent_causal_proof_resolves_only_its_matching_ambiguous_order() {
    let source = tempfile::tempdir().unwrap();
    let clocks = [
        clock("mongo", Source::MongoMajority),
        clock("runtime", Source::Runtime),
    ];
    let before = witness("mongo", Source::MongoMajority);
    let after = witness("runtime", Source::Runtime);
    let before = Event {
        at: before.at.clone(),
        witness: before,
    };
    let after = Event {
        at: after.at.clone(),
        witness: after,
    };
    let scope = CausalScope {
        candidate_commit: Commit::new("a".repeat(40)).unwrap(),
        run_id: id("run"),
        manifest_sha256: digest(b"manifest"),
        case_id: id("case"),
        sample_id: id("sample"),
        subject_ref: id("subject"),
        operation_ref: id("operation"),
        generation: uint(1),
        fence: uint(2),
    };
    let receipt = clock::CausalReceipt {
        scope: scope.clone(),
        predecessor: before.witness.artifact.clone(),
        successor: after.witness.artifact.clone(),
        source: Source::MongoMajority,
        source_ref: id("mongo"),
        at: before.at.clone(),
    };
    let bytes = serde_json::to_vec(&receipt).unwrap();
    let proof_artifact = Artifact {
        path: "causal.json".into(),
        sha256: digest(&bytes),
        locator: Some(id("proof")),
    };
    fs::create_dir(source.path().join("artifacts")).unwrap();
    fs::write(source.path().join(&receipt.predecessor.path), b"mongo").unwrap();
    fs::write(source.path().join(&receipt.successor.path), b"runtime").unwrap();
    fs::write(source.path().join(&proof_artifact.path), bytes).unwrap();
    assert_eq!(
        causal_order(&before, &after, &clocks, &scope, None),
        Verdict::Blocked
    );
    let proof = VerifiedCausalProof::read(source.path(), &proof_artifact, &scope, &clocks).unwrap();
    assert_eq!(
        causal_order(&before, &after, &clocks, &scope, Some(&proof)),
        Verdict::Pass
    );
    assert_eq!(
        causal_order(&after, &before, &clocks, &scope, Some(&proof)),
        Verdict::Fail
    );
}

pub(crate) fn migration(manifest: &Manifest) -> crate::alv2::config::preflight::MigrationEvidence {
    use crate::alv2::config::preflight::{IndexObservation, MigrationEvidence};
    let checksum = digest(b"migration-plan");
    let index = |collection, keys: &[&str], unique, partial_turn_sequence| IndexObservation {
        collection: id(collection),
        keys: keys.iter().map(|key| id(key)).collect(),
        directions: keys.iter().map(|_| Int::new(1).unwrap()).collect(),
        unique,
        partial_turn_sequence,
    };
    MigrationEvidence {
        locator: id("migration"),
        candidate_commit: manifest.candidate_commit.clone(),
        lane: manifest.lane,
        run_id: manifest.run_id.clone(),
        mongo_db: manifest.mongo_db.clone(),
        replica_set: true,
        majority_confirmed: true,
        migration_id: id("atomic-lifecycle-v2-convergence-safety"),
        expected_checksum: checksum.clone(),
        completion_checksum: checksum.clone(),
        attempt_checksum: checksum,
        attempt_ref: id("attempt"),
        completion_attempt_ref: id("attempt"),
        attempt_fence: uint(1),
        completion_fence: uint(1),
        attempt_completed: true,
        indexes: vec![
            index("outbox_debts", &["debt_key"], true, false),
            index(
                "outbox_debts",
                &["status", "shard_id", "next_attempt_at_ms"],
                false,
                false,
            ),
            index("outbox_debts", &["status", "created_at_ms"], false, false),
            index("agent_log", &["agent_id", "turn_id", "seq_no"], true, true),
        ],
    }
}

pub(crate) fn operator_status(
    manifest: &Manifest,
) -> crate::alv2::config::preflight::OperatorStatus {
    use crate::alv2::config::preflight::OperatorStatus;
    let image = |role| {
        manifest
            .images
            .iter()
            .find(|image| image.role == role)
            .unwrap()
            .digest
            .clone()
    };
    OperatorStatus {
        locator: id("status"),
        operator_ref: manifest.operator_ref.clone(),
        candidate_commit: manifest.candidate_commit.clone(),
        lane: manifest.lane,
        run_id: manifest.run_id.clone(),
        phase: manifest.preflight.phase,
        lane_scope_ref: manifest.preflight.lane_scope_ref.clone(),
        ready: true,
        batch_renewal_override: Unset::Unset,
        runtime_contract: uint(4),
        ready_replicas: manifest
            .replicas
            .iter()
            .map(|replica| replica.r#ref.clone())
            .collect(),
        standard_digest: image(ImageRole::RuntimeStandard),
        desktop_digest: image(ImageRole::RuntimeDesktop),
    }
}

pub(crate) fn write_typed<T: Serialize>(root: &Path, reference: &mut Artifact, value: &T) {
    let bytes = serde_json::to_vec(value).unwrap();
    reference.sha256 = digest(&bytes);
    let target = root.join(&reference.path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, bytes).unwrap();
}

pub(crate) fn populate_manifest_artifacts(root: &Path, manifest: &mut Manifest) {
    let migration = migration(manifest);
    write_typed(root, &mut manifest.preflight.migration_ref, &migration);
    let status = operator_status(manifest);
    write_typed(root, &mut manifest.preflight.operator_status_ref, &status);
    for index in 0..manifest.replicas.len() {
        let replica = &manifest.replicas[index];
        let identity = crate::alv2::config::ReplicaIdentity {
            locator: replica.build_ref.locator.clone().unwrap(),
            operator_ref: manifest.operator_ref.clone(),
            origin_sha256: digest(format!("https://replica-{index}.example.invalid/").as_bytes()),
            observation_public_key: digest(b"synthetic public key"),
            run_id: manifest.run_id.clone(),
            candidate_commit: manifest.candidate_commit.clone(),
            lane: manifest.lane,
            replica_ref: replica.r#ref.clone(),
            process_ref: replica.process_ref.clone(),
            image_digest: replica.image_digest.clone(),
            ready: true,
        };
        write_typed(root, &mut manifest.replicas[index].build_ref, &identity);
    }
    for index in 0..manifest.clocks.len() {
        let clock = &manifest.clocks[index];
        let calibration = source::ClockCalibration::for_clock(
            manifest,
            clock,
            clock.calibration_ref.locator.clone().unwrap(),
        );
        write_typed(
            root,
            &mut manifest.clocks[index].calibration_ref,
            &calibration,
        );
    }
    let mut artifacts = BTreeMap::new();
    validation::scan_artifacts(manifest, &mut artifacts).unwrap();
    for artifact in artifacts.values() {
        let target = root.join(&artifact.path);
        if !target.exists() {
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, target.file_stem().unwrap().to_str().unwrap()).unwrap();
        }
    }
}

#[test]
fn imported_observations_bind_locator_scope_value_and_event_stamp() {
    let scratch = tempfile::tempdir().unwrap();
    let source_root = scratch.path().join("source");
    let output = scratch.path().join("bundle");
    fs::create_dir(&source_root).unwrap();
    let mut manifest = manifest();
    populate_manifest_artifacts(&source_root, &mut manifest);
    let sink = EvidenceSink::create(&output, &manifest).unwrap();
    sink.import_manifest_artifacts(&source_root).unwrap();
    let mut sample = sample_for_case(
        &manifest,
        sink.manifest_sha256(),
        &manifest.cases[0],
        id("sample"),
        &stamp("runner", "2026-01-01T00:00:00Z", Some(0), 1),
        Execution::Completed,
        id("complete"),
    )
    .unwrap();
    sample.subjects.push(Subject {
        subject_ref: id("subject"),
        role: SubjectRole::Primary,
        owner_ref: id("owner"),
        resource_ref: id("resource"),
        operation_ref: Some(id("operation")),
        parent_ref: None,
        original_request_sha256: Some(digest(b"request")),
    });
    let scope = source::ObservationScope::for_sample(&manifest, &sample, sample.subjects.clone());
    let at = stamp("runner", "2026-01-01T00:00:00.000000100Z", Some(100), 1);
    let start_at = stamp("runner", "2026-01-01T00:00:00Z", Some(0), 1);
    let mut reference = artifact("observations");
    reference.locator = Some(id("actual"));
    let witness = Witness {
        source: Source::Runner,
        source_ref: id("runner"),
        at: at.clone(),
        artifact: reference.clone(),
    };
    let start = Event {
        at: start_at,
        witness: witness.clone(),
    };
    let end = Event {
        at: at.clone(),
        witness: witness.clone(),
    };
    let measure = Measure {
        value: ns(100),
        unit: MeasureUnit::Ns,
        start: start.clone(),
        end: end.clone(),
        witness: witness.clone(),
    };
    let claims = BTreeMap::from([
        ("event:dispatch".into(), json!({"event_at":start.at})),
        ("event:terminal".into(), json!({"event_at":end.at})),
        ("measure:e2e".into(), source::measurement_claim(&measure)),
        ("fact:count".into(), json!(1)),
    ]);
    let actual = source::SourceRecord {
        locator: id("actual"),
        scope,
        source: Source::Runner,
        source_ref: id("runner"),
        observed_at: at,
        claims,
    };
    let mut wrong = actual.clone();
    wrong.locator = id("wrong-case");
    wrong.scope.case_id = id("other-case");
    write_typed(&output, &mut reference, &vec![actual, wrong]);
    let witness = Witness {
        artifact: reference.clone(),
        ..witness
    };
    let start = Event {
        witness: witness.clone(),
        ..start
    };
    let end = Event {
        witness: witness.clone(),
        ..end
    };
    let measure = Measure {
        start: start.clone(),
        end: end.clone(),
        witness: witness.clone(),
        ..measure
    };
    sample.events.insert("dispatch".into(), start);
    sample.events.insert("terminal".into(), end);
    sample.measurements.insert("e2e".into(), measure);
    sample.facts.insert(
        "count".into(),
        Fact {
            value: FactValue::Int(Int::new(1).unwrap()),
            witness,
        },
    );
    let result = OperationResult {
        sample: sample.clone(),
        faults: vec![],
        reconciliation: vec![],
    };
    sink.append(&result).unwrap();
    assert!(sink.finish().is_ok());
    let path = output.join("samples.jsonl");
    let write_sample = |sample: &Sample| fs::write(&path, serialized(sample).unwrap()).unwrap();
    for locator in ["wrong-case", "unknown"] {
        let mut changed = sample.clone();
        changed
            .facts
            .get_mut("count")
            .unwrap()
            .witness
            .artifact
            .locator = Some(id(locator));
        write_sample(&changed);
        assert!(EvidenceBundle::read(&output).is_err());
    }
    let mut changed = sample.clone();
    changed.facts.get_mut("count").unwrap().value = FactValue::Int(Int::new(0).unwrap());
    write_sample(&changed);
    assert!(EvidenceBundle::read(&output).is_err());
    let altered = stamp("runner", "2026-01-01T00:00:00.000000050Z", Some(50), 1);
    let mut changed = sample.clone();
    changed.events.get_mut("terminal").unwrap().at = altered.clone();
    let changed_measure = changed.measurements.get_mut("e2e").unwrap();
    changed_measure.end.at = altered;
    changed_measure.value = ns(50);
    write_sample(&changed);
    assert!(EvidenceBundle::read(&output).is_err());
    let mut changed = sample.clone();
    let mut dynamic = clock("replacement-clock", Source::Runner);
    let calibration = source::ClockCalibration::for_clock(
        &manifest,
        &dynamic,
        dynamic.calibration_ref.locator.clone().unwrap(),
    );
    write_typed(&output, &mut dynamic.calibration_ref, &calibration);
    dynamic.incarnation_ref = id("wrong-process");
    changed.observed_clocks.push(dynamic);
    write_sample(&changed);
    assert!(EvidenceBundle::read(&output).is_err());
}

#[test]
fn jsonl_error_reports_input_name_and_one_based_line() {
    for bytes in [
        b"{}\n{\"x\":1,\"x\":2}\n".as_slice(),
        b"{}\n{\"x\":1".as_slice(),
    ] {
        let error = encoding::jsonl::<serde_json::Value>("reconcile.jsonl", bytes).unwrap_err();
        assert!(matches!(
            error,
            Error::JsonLine {
                file: "reconcile.jsonl",
                line: 2,
                ..
            }
        ));
    }
}
