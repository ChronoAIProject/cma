use super::*;
use sha2::{Digest, Sha256};
use std::{fs, io::ErrorKind};

#[test]
fn registry_covers_every_required_row_and_variant() {
    assert_eq!(
        catalog::ROWS.map(|row| row.id),
        [
            "8.1-1A", "8.1-1B", "8.1-2", "8.1-3", "8.1-4", "8.1-5", "8.1-6", "8.1-7", "8.1-8",
            "8.1-9", "8.2-1", "8.2-2", "8.2-3", "8.2-4", "8.3-1", "8.3-2", "8.3-3", "8.3-4",
            "8.3-5",
        ]
    );
    assert!(catalog::ROWS.iter().all(|row| row.valid()));
    let expected_variants = [5, 4, 8, 5, 4, 9, 4, 6, 7, 11, 2, 1, 1, 1, 2, 2, 3, 2, 1];
    assert_eq!(
        catalog::ROWS.map(|row| row.variants.len()),
        expected_variants
    );
    assert_eq!(
        catalog::ROWS
            .iter()
            .map(|row| row.replay_operations.len())
            .sum::<usize>(),
        20
    );
    assert_eq!(row("8.1-1A").unwrap().minimum_cases(), 213);
    let workspace = row("8.1-2").unwrap();
    let paused = workspace
        .variants
        .iter()
        .find(|variant| variant.name == "workspace_delete_paused")
        .unwrap();
    assert_eq!(paused.measurements[0].p95_max_ns, Some(80_000_000));
    assert_eq!(paused.measurements[0].max_ns, None);
    let stream = row("8.3-5").unwrap();
    assert_eq!(stream.variants[0].measurements.len(), 10);
    assert!(stream.variants[0].measurements[..5]
        .iter()
        .all(|rule| rule.max_ns == Some(300_000_000)));
}

fn frozen_inputs(root: &Path) -> String {
    let mut index = String::new();
    for path in [
        "manifest.json",
        "samples.jsonl",
        "faults.jsonl",
        "reconcile.jsonl",
    ] {
        let bytes = format!("synthetic {path}\n");
        fs::write(root.join(path), bytes.as_bytes()).unwrap();
        index.push_str(&format!("{:x}  {path}\n", Sha256::digest(bytes)));
    }
    fs::write(root.join("checksums.txt"), &index).unwrap();
    index
}

#[test]
fn diagnostic_cannot_authorize_full_gate() {
    let root = tempfile::tempdir().unwrap();
    let lane = root.path().join("lane.json");
    fs::write(&lane, b"{}").unwrap();
    frozen_inputs(root.path());
    assert_eq!(checksums::verify(root.path()), Ok(()));
    assert!(verify(root.path()).is_err());
    assert!(!root.path().join("summary.json").exists());
}

#[test]
fn checksum_verification_rejects_mutation_and_preserves_missing_input() {
    let root = tempfile::tempdir().unwrap();
    let index = frozen_inputs(root.path());
    fs::remove_file(root.path().join("faults.jsonl")).unwrap();
    assert_eq!(
        checksums::verify(root.path()),
        Err(checksums::Error::Io(ErrorKind::NotFound))
    );
    fs::write(root.path().join("samples.jsonl"), b"changed").unwrap();
    assert_eq!(
        checksums::verify(root.path()),
        Err(checksums::Error::DigestMismatch)
    );
    for name in [
        "../other.json",
        "/absolute.json",
        "file//repeat",
        "manifest.json",
    ] {
        fs::write(
            root.path().join("checksums.txt"),
            format!("{index}{}  {name}\n", "0".repeat(64)),
        )
        .unwrap();
        assert_eq!(
            checksums::verify(root.path()),
            Err(checksums::Error::Malformed)
        );
    }
}

#[test]
fn report_recomputes_thresholds_and_provenance() {
    use super::validator_fixtures::{p95_vector, single_sla, verdict};
    use crate::alv2::types::{Row, Verdict};
    let measured = single_sla(
        Row::Row814,
        "turn_admit",
        &p95_vector(20_000_000, 40_000_001, 41_000_000),
    );
    assert_eq!(measured.n.get(), 100);
    assert_eq!(measured.p95_ns.unwrap().get(), 40_000_001);
    assert_eq!(measured.p95_ms, Some(40.0));
    assert_eq!(verdict(&measured, "p95"), Verdict::Fail);
}

#[test]
fn sandbox_rows_require_each_independent_replay_group() {
    use super::validator_fixtures::empty_bundle;
    use crate::alv2::types::{Purpose, Row, Verdict};

    let root = tempfile::tempdir().unwrap();
    let report = report::compute(root.path(), &empty_bundle(Purpose::FullGate)).unwrap();
    for (id, variants) in [
        (Row::Row816, ["pause_manual", "pause_idle"]),
        (Row::Row817, ["revive_manual", "revive_message"]),
        (Row::Row818, ["update_active", "update_paused"]),
        (Row::Row819, ["retire", "account_erasure"]),
    ] {
        let row = report.rows.iter().find(|row| row.row_id == id).unwrap();
        for variant in variants {
            let id = format!("operation_replay_{variant}");
            let check = row
                .checks
                .iter()
                .find(|check| check.check_id.as_str() == id)
                .unwrap();
            assert_eq!(check.verdict, Verdict::Blocked);
            assert_eq!(check.reason_code.as_str(), "operation_replay_trials");
        }
    }
}

#[test]
fn offline_verifier_distinguishes_incomplete_and_invalid_plans() {
    use super::validator_fixtures::empty_bundle;
    use crate::alv2::types::{Purpose, Verdict};

    let scratch = tempfile::tempdir().unwrap();
    let mut bundle = empty_bundle(Purpose::RowDiagnostic);
    for (population, expected, reason) in [
        (None, Verdict::Blocked, "insufficient_planned_cases"),
        (Some("wrong"), Verdict::Fail, "invalid_population"),
    ] {
        if let Some(population) = population {
            bundle.manifest.cases[0].population = timing::id(population);
        }
        let report = report::compute(scratch.path(), &bundle).unwrap();
        let check = report
            .global_checks
            .iter()
            .find(|check| check.check_id.as_str() == "planned_case_coverage")
            .unwrap();
        assert_eq!(check.verdict, expected);
        assert_eq!(check.reason_code.as_str(), reason);
        assert_eq!(report.global_verdict, expected);
    }
}

#[test]
fn review_digest_binds_exact_inputs_and_role_decisions() {
    use super::validator_fixtures::empty_bundle;
    use crate::alv2::{evidence, types::Verdict};
    use serde_json::json;
    use std::fs;
    let root = tempfile::tempdir().unwrap();
    let report = super::report::compute(
        root.path(),
        &empty_bundle(crate::alv2::types::Purpose::FullGate),
    )
    .unwrap();
    let decision = |role, name: &str, choice| {
        let bytes = name.as_bytes();
        fs::write(root.path().join(name), bytes).unwrap();
        json!({
            "role": role,
            "identity_ref": name,
            "decision": choice,
            "signed_utc": "2026-01-01T00:00:00Z",
            "approval_ref": {
                "path": name,
                "sha256": evidence::digest(bytes),
                "locator": null
            },
            "review_payload_sha256": &report.review_payload_sha256
        })
    };
    let mut reviews = json!({
        "schema_version": report.schema_version,
        "run_id": &report.run_id,
        "lane": report.lane,
        "candidate_commit": &report.candidate_commit,
        "manifest_sha256": &report.manifest_sha256,
        "review_payload_sha256": &report.review_payload_sha256,
        "input_digests": &report.input_digests,
        "approvals": [decision("CMA Local K8s Manager", "fixture-local", "APPROVE")]
    });
    let write = |reviews: &serde_json::Value| {
        fs::write(
            root.path().join("review-approvals.json"),
            serde_json::to_vec(reviews).unwrap(),
        )
        .unwrap();
    };
    let authenticate = |decision: &super::review::Decision, bytes: &[u8]| {
        if decision.identity_ref.as_str().as_bytes() == bytes {
            Verdict::Pass
        } else {
            Verdict::Fail
        }
    };
    write(&reviews);
    assert_eq!(
        super::review::verify(root.path(), &report, authenticate),
        Verdict::Blocked
    );
    reviews["approvals"].as_array_mut().unwrap().push(decision(
        "CMA Principal Engineer",
        "fixture-pe",
        "APPROVE",
    ));
    write(&reviews);
    assert_eq!(
        super::review::verify(root.path(), &report, authenticate),
        Verdict::Pass
    );
    assert_eq!(
        super::review::verify(root.path(), &report, |_, _| Verdict::Blocked),
        Verdict::Blocked
    );

    reviews["approvals"][1]["decision"] = json!("REJECT");
    write(&reviews);
    assert_eq!(
        super::review::verify(root.path(), &report, authenticate),
        Verdict::Fail
    );
    reviews["approvals"][1]["decision"] = json!("APPROVE");
    reviews["run_id"] = json!("wrong-scope");
    write(&reviews);
    assert_eq!(
        super::review::verify(root.path(), &report, authenticate),
        Verdict::Fail
    );
}

#[test]
fn composed_scenarios_register_the_mandatory_catalog() {
    use crate::alv2::{
        create,
        evidence::tests as fixture,
        idempotency, multireplica, sandbox,
        types::{CaseClass, PlanCase, Purpose},
        workspace_agent,
    };

    let mut registered = create::cases();
    registered.extend(workspace_agent::cases());
    registered.extend(sandbox::cases());
    registered.extend(multireplica::cases());
    registered.extend(idempotency::cases());

    for row_id in coverage::ROW_IDS {
        let row = coverage::requirement(row_id);
        let mut manifest = fixture::manifest();
        manifest.purpose = Purpose::RowDiagnostic;
        manifest.cases.clear();
        for spec in registered.iter().filter(|spec| spec.row == row_id) {
            let count = match spec.class {
                CaseClass::Realism | CaseClass::Warmup => 1,
                CaseClass::Sla => catalog::MIN_SLA_CASES,
                CaseClass::Workload | CaseClass::Fault | CaseClass::Conformance => {
                    catalog::MIN_TRIALS
                }
            };
            manifest.cases.extend((1..=count).map(|ordinal| PlanCase {
                case_id: timing::id(format!("{}.{}.{}", row.id, spec.variant, ordinal)),
                row_id,
                variant: fixture::id(spec.variant),
                population: fixture::id(spec.population),
                class: spec.class,
                fixture_id: fixture::id("fixture"),
                ordinal: fixture::uint(ordinal as u64),
                max_observation_ns: fixture::ns(1),
                expected_fault_kinds: spec.expected_fault_kinds.to_vec(),
                scenario_offset_tolerance_ns: fixture::ns(0),
                max_observation_gap_ns: fixture::ns(0),
            }));
        }
        assert_eq!(
            coverage::validate(&manifest, &Scope::Row(row), &registered),
            Ok(()),
            "catalog registration for {}",
            row.id
        );
    }
}
