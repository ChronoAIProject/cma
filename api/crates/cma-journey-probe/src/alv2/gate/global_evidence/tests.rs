use super::*;
use crate::alv2::{
    evidence::tests::{artifact, id, stamp, uint},
    gate::validator_fixtures::empty_bundle,
    types::Purpose,
};
use std::fs;

fn write_artifact(root: &Path, name: &str) -> Artifact {
    let mut artifact = artifact(name);
    let bytes = format!("synthetic {name} evidence");
    let path = root.join(&artifact.path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, &bytes).unwrap();
    artifact.sha256 = evidence::digest(bytes.as_bytes());
    artifact
}

fn witness(root: &Path, name: &str, source: Source) -> Witness {
    Witness {
        source,
        source_ref: id(name),
        at: stamp("runner", "2026-01-01T01:00:00Z", None, 1),
        artifact: write_artifact(root, name),
    }
}

fn entry(root: &Path, reference: &str) -> CleanupEntry {
    CleanupEntry {
        reference: id(reference),
        status: CleanupStatus::Restored,
        evidence: write_artifact(root, &format!("restore-{reference}")),
    }
}

fn cleanup_record(root: &Path, bundle: &EvidenceBundle) -> CleanupWitness {
    let manifest = &bundle.manifest;
    CleanupWitness {
        schema_version: manifest.schema_version,
        run_id: manifest.run_id.clone(),
        manifest_sha256: bundle.manifest_sha256.clone(),
        lane: manifest.lane,
        candidate_commit: manifest.candidate_commit.clone(),
        operator_ref: manifest.operator_ref.clone(),
        lane_scope_ref: manifest.preflight.lane_scope_ref.clone(),
        started: stamp("runner", "2026-01-01T01:00:00Z", None, 1),
        finished: stamp("runner", "2026-01-01T01:05:00Z", None, 1),
        fixtures: vec![entry(root, "fixture")],
        faults: vec![],
        replicas: (0..3)
            .map(|i| entry(root, &format!("replica-{i}")))
            .collect(),
        lane_clean: true,
        other_lanes_preserved: true,
        witness: witness(root, "cleanup-source", Source::K8sOperator),
    }
}

fn save<T: Serialize>(root: &Path, name: &str, record: &T) {
    fs::write(root.join(name), serde_json::to_vec(record).unwrap()).unwrap();
}

fn cleanup_verdict(
    root: &Path,
    bundle: &EvidenceBundle,
    record: &CleanupWitness,
) -> (Verdict, String) {
    save(root, CLEANUP_FILE, record);
    let (check, artifact) = cleanup(root, bundle);
    assert!(artifact.is_some());
    (check.verdict, check.reason_code.as_str().to_owned())
}

#[test]
fn cleanup_witness_binds_the_run_and_every_restored_fixture() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let bundle = empty_bundle(Purpose::FullGate);
    assert_eq!(cleanup(root, &bundle).0.verdict, Verdict::Blocked);

    let record = cleanup_record(root, &bundle);
    assert_eq!(
        cleanup_verdict(root, &bundle, &record),
        (Verdict::Pass, "verified_global_evidence".into())
    );

    let mut failed = record.clone();
    failed.replicas[1].status = CleanupStatus::Failed;
    assert_eq!(cleanup_verdict(root, &bundle, &failed).0, Verdict::Fail);

    let mut unavailable = record.clone();
    unavailable.fixtures[0].status = CleanupStatus::Unavailable;
    assert_eq!(
        cleanup_verdict(root, &bundle, &unavailable),
        (Verdict::Blocked, "cleanup_restoration_unavailable".into())
    );

    let mut partial = record.clone();
    partial.replicas.pop();
    assert_eq!(
        cleanup_verdict(root, &bundle, &partial),
        (Verdict::Blocked, "cleanup_replica_coverage".into())
    );

    let mut foreign = record.clone();
    foreign.run_id = id("another-run");
    assert_eq!(
        cleanup_verdict(root, &bundle, &foreign),
        (Verdict::Fail, "cleanup_scope_mismatch".into())
    );

    let mut dirty = record;
    dirty.other_lanes_preserved = false;
    assert_eq!(
        cleanup_verdict(root, &bundle, &dirty),
        (Verdict::Fail, "cleanup_lane_state".into())
    );

    fs::write(root.join(CLEANUP_FILE), b"{\"schema_version\":1,").unwrap();
    assert_eq!(cleanup(root, &bundle).0.verdict, Verdict::Fail);
}

#[test]
fn cleanup_cannot_start_before_the_last_reconciliation() {
    use crate::alv2::{
        evidence::tests::ns,
        types::{Coverage, Domain, Reconcile, ReconcileStatus, Row, Stage, Utc},
    };

    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let mut bundle = empty_bundle(Purpose::FullGate);
    let manifest = &bundle.manifest;
    let late = Reconcile {
        schema_version: manifest.schema_version,
        run_id: manifest.run_id.clone(),
        manifest_sha256: bundle.manifest_sha256.clone(),
        case_id: id("case"),
        sample_id: id("sample"),
        reconcile_id: id("late-observation"),
        subject_ref: id("subject"),
        stage: Stage::Settled,
        coverage: Coverage::Complete,
        scope_ref: id("scope"),
        witness: witness(root, "late-source", Source::MongoMajority),
        included_refs: vec![],
        excluded_refs: vec![],
        facts: Default::default(),
        row: Row::Row811A,
        utc: Utc::new("2026-01-01T01:10:00Z").unwrap(),
        mono_ns: ns(0),
        authority: Domain::M,
        status: ReconcileStatus::Observed,
        expected: Default::default(),
        observed: Default::default(),
    };
    bundle.reconciliation.push(late);
    let record = cleanup_record(root, &bundle);
    assert_eq!(
        cleanup_verdict(root, &bundle, &record),
        (Verdict::Fail, "cleanup_before_reconciliation".into())
    );
}

fn gate_record(root: &Path, bundle: &EvidenceBundle) -> GateRecord {
    let manifest = &bundle.manifest;
    GateRecord {
        schema_version: manifest.schema_version,
        run_id: manifest.run_id.clone(),
        manifest_sha256: bundle.manifest_sha256.clone(),
        candidate_commit: manifest.candidate_commit.clone(),
        commands: REQUIRED_GATES
            .iter()
            .map(|(gate, argv, tests)| GateCommand {
                gate: id(gate),
                argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
                source_commit: manifest.candidate_commit.clone(),
                exit_code: Int::new(0).unwrap(),
                executed_tests: tests.then(|| uint(12)),
                ignored_tests: tests.then(|| uint(0)),
                log: write_artifact(root, &format!("gate-{gate}")),
            })
            .collect(),
        witness: witness(root, "gate-source", Source::Validator),
    }
}

fn gate_verdict(root: &Path, bundle: &EvidenceBundle, record: &GateRecord) -> (Verdict, String) {
    save(root, GATES_FILE, record);
    let check = physical_gates(root, bundle);
    (check.verdict, check.reason_code.as_str().to_owned())
}

#[test]
fn physical_gates_require_every_exact_command_green_on_the_candidate() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let bundle = empty_bundle(Purpose::FullGate);
    assert_eq!(physical_gates(root, &bundle).verdict, Verdict::Blocked);

    let record = gate_record(root, &bundle);
    assert_eq!(
        gate_verdict(root, &bundle, &record),
        (Verdict::Pass, "verified_global_evidence".into())
    );

    let mut red = record.clone();
    red.commands[6].exit_code = Int::new(101).unwrap();
    assert_eq!(
        gate_verdict(root, &bundle, &red),
        (Verdict::Fail, "gate_command_failed".into())
    );

    let mut empty = record.clone();
    empty.commands[2].executed_tests = Some(uint(0));
    assert_eq!(
        gate_verdict(root, &bundle, &empty),
        (Verdict::Fail, "gate_executed_no_tests".into())
    );

    let mut relaxed = record.clone();
    relaxed.commands[6].argv.truncate(6);
    assert_eq!(
        gate_verdict(root, &bundle, &relaxed),
        (Verdict::Fail, "gate_command_identity".into())
    );

    let mut stale = record.clone();
    stale.commands[0].source_commit = crate::alv2::types::Commit::new("b".repeat(40)).unwrap();
    assert_eq!(
        gate_verdict(root, &bundle, &stale),
        (Verdict::Fail, "gate_command_identity".into())
    );

    let mut incomplete = record;
    incomplete.commands.pop();
    assert_eq!(
        gate_verdict(root, &bundle, &incomplete),
        (Verdict::Blocked, "gate_command_missing".into())
    );
}
