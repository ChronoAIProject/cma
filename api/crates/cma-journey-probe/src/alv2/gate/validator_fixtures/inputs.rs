use super::fixture;
use crate::alv2::{
    evidence::{self, source::ClockCalibration, Error, EvidenceBundle, EvidenceSink},
    gate::{execute, report, review},
    types::{Execution, OperationResult, PreflightStatus, Report, Sample, Verdict},
};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

struct FrozenInput {
    _scratch: tempfile::TempDir,
    directory: PathBuf,
    sample: Sample,
}

impl FrozenInput {
    fn new() -> Self {
        Self::with_execution(Execution::Completed)
    }

    fn with_execution(execution: Execution) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("source");
        let directory = scratch.path().join("bundle");
        fs::create_dir_all(source.join("artifacts")).unwrap();
        let mut manifest = fixture::manifest();
        manifest.preflight.status = PreflightStatus::Blocked;
        let clock = &manifest.clocks[0];
        let calibration = ClockCalibration::for_clock(
            &manifest,
            clock,
            clock.calibration_ref.locator.clone().unwrap(),
        );
        let calibration_bytes = serde_json::to_vec(&calibration).unwrap();
        fs::write(source.join(&clock.calibration_ref.path), &calibration_bytes).unwrap();
        manifest.clocks[0].calibration_ref.sha256 = evidence::digest(&calibration_bytes);
        let supporting_artifacts = manifest
            .images
            .iter()
            .map(|image| &image.witness)
            .chain(manifest.replicas.iter().map(|replica| &replica.build_ref))
            .chain(
                manifest
                    .fixtures
                    .iter()
                    .map(|fixture| &fixture.manifest_ref),
            )
            .chain([
                &manifest.operator_authorization_ref,
                &manifest.wave_approval_ref,
                &manifest.preflight.migration_ref,
                &manifest.preflight.operator_status_ref,
                &manifest.preflight.fixture_capacity_ref,
                &manifest.policy.cpu_basis_approval,
                &manifest.policy.memory_policy_approval,
                &manifest.policy.cas_conflict_policy_ref,
            ])
            .chain(&manifest.policy.deadline_interpretation_ref);
        for artifact in supporting_artifacts {
            let path = source.join(&artifact.path);
            fs::write(&path, path.file_stem().unwrap().to_str().unwrap()).unwrap();
        }

        let sink = EvidenceSink::create(&directory, &manifest).unwrap();
        sink.import_manifest_artifacts(&source).unwrap();
        let mut sample = evidence::sample_for_case(
            &manifest,
            sink.manifest_sha256(),
            &manifest.cases[0],
            fixture::id("sample"),
            &fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1),
            execution,
            fixture::id("observed"),
        )
        .unwrap();
        let reference = fixture::artifact("raw-observation");
        fs::write(directory.join(&reference.path), b"raw-observation").unwrap();
        sample.raw_refs.push(reference);
        let written = execute::record_case(
            &sink,
            &OperationResult {
                sample: sample.clone(),
                faults: vec![],
                reconciliation: vec![],
            },
        );
        match execution {
            Execution::Completed => written.unwrap(),
            Execution::Failed | Execution::Timeout => assert!(matches!(
                written,
                Err(Error::Invalid("qualification case execution failed"))
            )),
            Execution::Unknown | Execution::NotStarted | Execution::Skipped => assert!(matches!(
                written,
                Err(Error::Invalid("qualification case execution incomplete"))
            )),
        }
        assert_eq!(sink.finish().unwrap().samples, [sample.clone()]);
        Self {
            _scratch: scratch,
            directory,
            sample,
        }
    }

    fn refresh_checksums(&self) -> &Path {
        super::super::checksums::write(&self.directory).unwrap();
        super::super::checksums::verify(&self.directory).unwrap();
        &self.directory
    }
}

#[test]
fn finite_runner_preserves_evidence_for_failed_and_unavailable_cases() {
    for execution in [Execution::Failed, Execution::Timeout, Execution::NotStarted] {
        let frozen = FrozenInput::with_execution(execution);
        let bundle = EvidenceBundle::read(frozen.refresh_checksums()).unwrap();
        assert_eq!(bundle.samples.len(), 1);
        assert_eq!(bundle.samples[0].execution, execution);
        assert!(!bundle.samples[0].ok);
    }
}

#[test]
fn f29_duplicate_primary_sample_fails_even_with_regenerated_checksums() {
    let frozen = FrozenInput::new();
    let path = frozen.directory.join("samples.jsonl");
    let first = fs::read_to_string(&path).unwrap();
    fs::write(path, format!("{first}{first}")).unwrap();
    assert!(matches!(
        EvidenceBundle::read(frozen.refresh_checksums()),
        Err(Error::Invalid("duplicate primary sample"))
    ));
}

#[test]
fn f30_duplicate_field_and_truncated_record_report_the_exact_line() {
    let frozen = FrozenInput::new();
    let valid = serde_json::to_string(&frozen.sample).unwrap();
    let duplicate = format!(
        "{{\"execution\":\"completed\",{}",
        valid.strip_prefix('{').unwrap()
    );
    let truncated = valid.strip_suffix('}').unwrap();
    for damaged in [duplicate.as_str(), truncated] {
        fs::write(
            frozen.directory.join("samples.jsonl"),
            format!("{valid}\n{damaged}\n"),
        )
        .unwrap();
        assert!(matches!(
            EvidenceBundle::read(frozen.refresh_checksums()),
            Err(Error::JsonLine {
                file: "samples.jsonl",
                line: 2,
                ..
            })
        ));
    }
}

#[test]
fn f31_raw_observation_digest_detects_replaced_bytes() {
    let frozen = FrozenInput::new();
    let artifact = &frozen.sample.raw_refs[0];
    fs::write(
        frozen.directory.join(&artifact.path),
        b"changed observation",
    )
    .unwrap();
    assert!(matches!(
        EvidenceBundle::read(frozen.refresh_checksums()),
        Err(Error::Invalid("artifact digest"))
    ));
}

#[test]
fn f32_valid_sample_shape_does_not_authorize_another_manifest_or_run() {
    let frozen = FrozenInput::new();
    let mut wrong_manifest = frozen.sample.clone();
    wrong_manifest.manifest_sha256 = evidence::digest(b"another manifest");
    let mut wrong_run = frozen.sample.clone();
    wrong_run.run_id = fixture::id("another-run");
    for sample in [wrong_manifest, wrong_run] {
        let bytes = serde_json::to_string(&sample).unwrap();
        fs::write(frozen.directory.join("samples.jsonl"), format!("{bytes}\n")).unwrap();
        assert!(matches!(
            EvidenceBundle::read(frozen.refresh_checksums()),
            Err(Error::Invalid("sample scope"))
        ));
    }
}

#[test]
fn a_changed_input_cannot_be_reindexed_as_verified() {
    use crate::alv2::gate::checksums;

    let frozen = FrozenInput::new();
    let directory = frozen.refresh_checksums();
    let index = directory.join("checksums.txt");
    let original_index = fs::read(&index).unwrap();
    let verified = checksums::verify(directory).unwrap();
    assert!(verified.matches(&EvidenceBundle::read(directory).unwrap().input_digests));
    let mut sample = frozen.sample.clone();
    sample.reason_code = fixture::id("changed-after-verification");
    fs::write(
        directory.join("samples.jsonl"),
        format!("{}\n", serde_json::to_string(&sample).unwrap()),
    )
    .unwrap();
    assert!(!verified.matches(&EvidenceBundle::read(directory).unwrap().input_digests));
    assert_eq!(
        checksums::write_for_verified(directory, &verified),
        Err(checksums::Error::DigestMismatch)
    );
    assert_eq!(fs::read(index).unwrap(), original_index);
}

fn fixture_signer(role: review::Role) -> (Ed25519KeyPair, &'static str) {
    let (seed, identity) = match role {
        review::Role::LocalOperator => (1, "fixture-operator"),
        review::Role::StagingOperator => (2, "fixture-staging"),
        review::Role::PrincipalEngineer => (3, "fixture-pe"),
    };
    (
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap(),
        identity,
    )
}

fn review_packet(directory: &Path, report: &Report, engineer_decision: &str) -> Value {
    let decision = |role: review::Role, choice: &str| {
        let (signer, identity) = fixture_signer(role);
        let path = format!("{identity}-{choice}");
        let mut entry = json!({
            "role": role,
            "identity_ref": identity,
            "decision": choice,
            "signed_utc": "2026-01-01T00:00:00Z",
            "approval_ref": {
                "path": path,
                "sha256": evidence::digest(b""),
                "locator": null
            },
            "review_payload_sha256": &report.review_payload_sha256
        });
        let unsigned: review::Decision = serde_json::from_value(entry.clone()).unwrap();
        let signature = signer.sign(&unsigned.fixture_signature_payload());
        fs::write(directory.join(path), signature.as_ref()).unwrap();
        entry["approval_ref"]["sha256"] = json!(evidence::digest(signature.as_ref()));
        entry
    };
    json!({
        "schema_version": report.schema_version,
        "run_id": &report.run_id,
        "lane": report.lane,
        "candidate_commit": &report.candidate_commit,
        "manifest_sha256": &report.manifest_sha256,
        "review_payload_sha256": &report.review_payload_sha256,
        "input_digests": &report.input_digests,
        "approvals": [
            decision(review::Role::LocalOperator, "APPROVE"),
            decision(review::Role::PrincipalEngineer, engineer_decision)
        ]
    })
}

fn check_review(directory: &Path, report: &Report, approvals: &Value) -> Verdict {
    fs::write(
        directory.join("review-approvals.json"),
        serde_json::to_vec(approvals).unwrap(),
    )
    .unwrap();
    review::verify(directory, report, authenticate_fixture_decision)
}

fn authenticate_fixture_decision(decision: &review::Decision, bytes: &[u8]) -> Verdict {
    let (trusted, identity) = fixture_signer(decision.role);
    if decision.identity_ref.as_str() == identity
        && UnparsedPublicKey::new(&ED25519, trusted.public_key())
            .verify(&decision.fixture_signature_payload(), bytes)
            .is_ok()
    {
        Verdict::Pass
    } else {
        Verdict::Fail
    }
}

#[test]
fn f57_unadapted_elapsed_ns_fails_the_schema_and_canonical_measure_keeps_precision() {
    use crate::alv2::types::{CaseClass, Row};

    let manifest = fixture::manifest();
    let (_, mut sample) = super::observations(
        &manifest,
        &evidence::digest(b"manifest"),
        Row::Row814,
        "turn_admit",
        CaseClass::Sla,
        &[("e2e", &[40_000_001])],
    )
    .pop()
    .unwrap();
    sample.elapsed_ms = Some(40.0);
    let normalized = serde_json::to_value(&sample).unwrap();
    assert_eq!(
        normalized["measurements"]["e2e"]["value"],
        json!("40000001")
    );
    let decoded = evidence::decode::<Sample>(&serde_json::to_vec(&normalized).unwrap()).unwrap();
    let measure = &decoded.measurements["e2e"];
    assert_eq!(decoded.elapsed_ms, Some(40.0));
    assert_eq!(measure.value.get(), 40_000_001);
    assert_eq!(
        measure.end.at.mono_ns.unwrap().get() - measure.start.at.mono_ns.unwrap().get(),
        measure.value.get()
    );

    let frozen = FrozenInput::new();
    assert_eq!(
        EvidenceBundle::read(frozen.refresh_checksums())
            .unwrap()
            .samples,
        std::slice::from_ref(&frozen.sample)
    );
    let mut legacy = serde_json::to_value(&frozen.sample).unwrap();
    legacy["elapsed_ns"] = json!(40_000_001);
    let raw = serde_json::to_string(&legacy).unwrap();
    fs::write(frozen.directory.join("samples.jsonl"), format!("{raw}\n")).unwrap();
    assert!(matches!(
        EvidenceBundle::read(frozen.refresh_checksums()),
        Err(Error::JsonLine {
            file: "samples.jsonl",
            line: 1,
            reason: "JSON schema",
        })
    ));
    let schema_error = serde_json::from_str::<Sample>(&raw).unwrap_err();
    assert!(schema_error
        .to_string()
        .contains("unknown field `elapsed_ns`"));
}

#[test]
fn f58_identical_frozen_inputs_reproduce_the_signed_review_payload() {
    use crate::alv2::gate::checksums;

    let frozen = FrozenInput::new();
    let directory = frozen.refresh_checksums();
    let verified = checksums::verify(directory).unwrap();
    let bundle = EvidenceBundle::read(directory).unwrap();
    assert!(verified.matches(&bundle.input_digests));
    let first = report::compute(directory, &bundle).unwrap();
    report::write(directory, &first, &bundle.manifest, &verified).unwrap();
    let first_bytes = fs::read(directory.join("summary.json")).unwrap();
    let approvals = review_packet(directory, &first, "APPROVE");
    assert_eq!(check_review(directory, &first, &approvals), Verdict::Pass);

    let verified_again = checksums::verify(directory).unwrap();
    let reopened = EvidenceBundle::read(directory).unwrap();
    assert_eq!(reopened.input_digests, bundle.input_digests);
    let repeated = report::compute(directory, &reopened).unwrap();
    report::write(directory, &repeated, &reopened.manifest, &verified_again).unwrap();
    assert_eq!(
        fs::read(directory.join("summary.json")).unwrap(),
        first_bytes
    );
    assert_eq!(repeated.review_payload_sha256, first.review_payload_sha256);
    assert_eq!(
        review::verify(directory, &repeated, authenticate_fixture_decision),
        Verdict::Pass
    );
}

#[test]
fn f59_approval_rejects_changed_input_payload_digest_and_run() {
    let frozen = FrozenInput::new();
    let directory = &frozen.directory;
    let bundle = EvidenceBundle::read(frozen.refresh_checksums()).unwrap();
    let report = report::compute(directory, &bundle).unwrap();
    let packet = review_packet(directory, &report, "APPROVE");
    assert_eq!(check_review(directory, &report, &packet), Verdict::Pass);

    let mut sample = frozen.sample.clone();
    sample.reason_code = fixture::id("changed-observation");
    fs::write(
        directory.join("samples.jsonl"),
        format!("{}\n", serde_json::to_string(&sample).unwrap()),
    )
    .unwrap();
    let revised = EvidenceBundle::read(frozen.refresh_checksums()).unwrap();
    let revised = report::compute(directory, &revised).unwrap();
    assert_ne!(revised.input_digests, report.input_digests);
    assert_ne!(revised.review_payload_sha256, report.review_payload_sha256);
    assert_eq!(check_review(directory, &revised, &packet), Verdict::Fail);

    for (field, value) in [
        (
            "review_payload_sha256",
            json!(evidence::digest(b"different review")),
        ),
        ("run_id", json!("different-run")),
    ] {
        let mut wrong = packet.clone();
        wrong[field] = value;
        assert_eq!(check_review(directory, &report, &wrong), Verdict::Fail);
    }
    let mut rewritten = packet.clone();
    rewritten["approvals"][1]["decision"] = json!("PENDING");
    assert_eq!(check_review(directory, &report, &rewritten), Verdict::Fail);
    let mut swapped = packet;
    swapped["approvals"][1]["approval_ref"] = swapped["approvals"][0]["approval_ref"].clone();
    assert_eq!(check_review(directory, &report, &swapped), Verdict::Fail);
}

#[test]
fn f60_one_role_or_a_pending_decision_cannot_finalize_review() {
    let frozen = FrozenInput::new();
    let directory = &frozen.directory;
    let bundle = EvidenceBundle::read(frozen.refresh_checksums()).unwrap();
    let report = report::compute(directory, &bundle).unwrap();
    let packet = review_packet(directory, &report, "APPROVE");
    assert_eq!(check_review(directory, &report, &packet), Verdict::Pass);

    let mut missing = packet.clone();
    missing["approvals"].as_array_mut().unwrap().pop();
    assert_eq!(check_review(directory, &report, &missing), Verdict::Blocked);

    let pending = review_packet(directory, &report, "PENDING");
    assert_eq!(check_review(directory, &report, &pending), Verdict::Blocked);
}
