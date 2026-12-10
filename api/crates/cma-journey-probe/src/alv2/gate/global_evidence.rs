//! Operator cleanup and static/compiled gate records required for a global PASS.
//!
//! Both files sit in the closed bundle beside the four inputs. The operator
//! writes `cleanup.json` after reconciliation; the integration owner writes
//! `gates.json` from the exact PE command list run on the candidate. Each check
//! is BLOCKED while its record is absent and FAIL for contradictory content.

use super::{report::missing, timing};
use crate::alv2::{
    evidence::{self, decode, verify_artifact, Error, EvidenceBundle},
    types::{
        Artifact, Check, Commit, FactValue, Id, Int, Lane, SchemaVersion, Sha, Source, Stamp, UInt,
        Verdict, Witness,
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io::ErrorKind, path::Path};

pub(super) const CLEANUP_FILE: &str = "cleanup.json";
pub(super) const GATES_FILE: &str = "gates.json";
const MAX_RECORD: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum CleanupStatus {
    #[serde(rename = "restored")]
    Restored,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "unavailable")]
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CleanupEntry {
    pub(super) reference: Id,
    pub(super) status: CleanupStatus,
    pub(super) evidence: Artifact,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CleanupWitness {
    pub(super) schema_version: SchemaVersion,
    pub(super) run_id: Id,
    pub(super) manifest_sha256: Sha,
    pub(super) lane: Lane,
    pub(super) candidate_commit: Commit,
    pub(super) operator_ref: Id,
    pub(super) lane_scope_ref: Id,
    pub(super) started: Stamp,
    pub(super) finished: Stamp,
    pub(super) fixtures: Vec<CleanupEntry>,
    pub(super) faults: Vec<CleanupEntry>,
    pub(super) replicas: Vec<CleanupEntry>,
    pub(super) lane_clean: bool,
    pub(super) other_lanes_preserved: bool,
    pub(super) witness: Witness,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GateCommand {
    pub(super) gate: Id,
    pub(super) argv: Vec<String>,
    pub(super) source_commit: Commit,
    pub(super) exit_code: Int,
    #[serde(deserialize_with = "crate::alv2::types::required_option")]
    pub(super) executed_tests: Option<UInt>,
    #[serde(deserialize_with = "crate::alv2::types::required_option")]
    pub(super) ignored_tests: Option<UInt>,
    pub(super) log: Artifact,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GateRecord {
    pub(super) schema_version: SchemaVersion,
    pub(super) run_id: Id,
    pub(super) manifest_sha256: Sha,
    pub(super) candidate_commit: Commit,
    pub(super) commands: Vec<GateCommand>,
    pub(super) witness: Witness,
}

/// PE-required static and compiled commands (WS-6 plan §8.1, U8 done gate),
/// each run from the repository root on the exact candidate.
pub(super) const REQUIRED_GATES: [(&str, &[&str], bool); 9] = [
    (
        "fmt",
        &[
            "cargo",
            "fmt",
            "--manifest-path",
            "api/Cargo.toml",
            "--all",
            "--check",
        ],
        false,
    ),
    (
        "check_workspace",
        &[
            "cargo",
            "check",
            "--manifest-path",
            "api/Cargo.toml",
            "--locked",
            "--workspace",
        ],
        false,
    ),
    (
        "test_qualification_crates",
        &[
            "cargo",
            "test",
            "--manifest-path",
            "api/Cargo.toml",
            "--locked",
            "-p",
            "cma-qualification",
            "-p",
            "cma-journey-probe",
        ],
        true,
    ),
    (
        "test_gate",
        &[
            "cargo",
            "test",
            "--manifest-path",
            "api/Cargo.toml",
            "--locked",
            "-p",
            "cma-journey-probe",
            "alv2::gate",
        ],
        true,
    ),
    (
        "test_qualification_hooks",
        &[
            "cargo",
            "test",
            "--manifest-path",
            "api/Cargo.toml",
            "--locked",
            "-p",
            "cma",
            "--features",
            "qualification-hooks",
            "qualification",
        ],
        true,
    ),
    (
        "deny",
        &[
            "cargo",
            "deny",
            "--manifest-path",
            "api/Cargo.toml",
            "check",
        ],
        false,
    ),
    (
        "clippy_workspace",
        &[
            "cargo",
            "clippy",
            "--manifest-path",
            "api/Cargo.toml",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        false,
    ),
    (
        "clippy_all_features",
        &[
            "cargo",
            "clippy",
            "--manifest-path",
            "api/Cargo.toml",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--",
            "-D",
            "warnings",
        ],
        false,
    ),
    (
        "test_workspace",
        &[
            "cargo",
            "test",
            "--manifest-path",
            "api/Cargo.toml",
            "--workspace",
        ],
        true,
    ),
];

fn read<T: serde::de::DeserializeOwned>(
    root: &Path,
    name: &str,
) -> Result<Option<(T, Artifact)>, Error> {
    let path = root.join(name);
    let bytes = match crate::config::bounded_read(&path, MAX_RECORD) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let artifact = Artifact {
        path: name.into(),
        sha256: evidence::digest(&bytes),
        locator: None,
    };
    Ok(Some((decode(&bytes)?, artifact)))
}

fn check(
    id: &str,
    outcome: Result<(), (Verdict, &'static str)>,
    artifact: Option<&Artifact>,
) -> Check {
    let mut check = missing(id);
    check.evidence_refs = artifact.into_iter().cloned().collect();
    let (verdict, reason) = match outcome {
        Ok(()) => (Verdict::Pass, "verified_global_evidence"),
        Err(failure) => failure,
    };
    check.verdict = verdict;
    check.observed =
        (verdict != Verdict::Blocked).then_some(FactValue::Bool(verdict == Verdict::Pass));
    check.reason_code = timing::id(reason);
    check
}

fn fail(reason: &'static str) -> (Verdict, &'static str) {
    (Verdict::Fail, reason)
}

fn artifact_outcome(
    root: &Path,
    artifact: &Artifact,
    reason: &'static str,
) -> Result<(), (Verdict, &'static str)> {
    verify_artifact(root, artifact).map_err(|error| match error {
        Error::Io(ErrorKind::NotFound) => (Verdict::Blocked, reason),
        _ => fail(reason),
    })
}

/// Verify the operator's cleanup and restoration record for the frozen bundle.
pub(super) fn cleanup(root: &Path, bundle: &EvidenceBundle) -> (Check, Option<Artifact>) {
    let (witness, artifact) = match read::<CleanupWitness>(root, CLEANUP_FILE) {
        Ok(Some(record)) => record,
        Ok(None) => return (missing("cleanup_witness"), None),
        Err(_) => {
            return (
                check("cleanup_witness", Err(fail("invalid_cleanup_record")), None),
                None,
            )
        }
    };
    let outcome = verify_cleanup(root, bundle, &witness);
    (
        check("cleanup_witness", outcome, Some(&artifact)),
        Some(artifact),
    )
}

fn verify_cleanup(
    root: &Path,
    bundle: &EvidenceBundle,
    witness: &CleanupWitness,
) -> Result<(), (Verdict, &'static str)> {
    let manifest = &bundle.manifest;
    if witness.schema_version != manifest.schema_version
        || witness.run_id != manifest.run_id
        || witness.manifest_sha256 != bundle.manifest_sha256
        || witness.lane != manifest.lane
        || witness.candidate_commit != manifest.candidate_commit
        || witness.operator_ref != manifest.operator_ref
        || witness.lane_scope_ref != manifest.preflight.lane_scope_ref
    {
        return Err(fail("cleanup_scope_mismatch"));
    }
    if !matches!(
        witness.witness.source,
        Source::Operator | Source::K8sOperator
    ) {
        return Err(fail("cleanup_source"));
    }
    artifact_outcome(root, &witness.witness.artifact, "cleanup_source_artifact")?;
    let started = witness.started.utc.unix_ns();
    let finished = witness.finished.utc.unix_ns();
    if finished < started {
        return Err(fail("cleanup_interval"));
    }
    // Reconciliation precedes cleanup: no authority observation may postdate its start.
    let uncertainty = i128::try_from(witness.started.uncertainty_ns.get())
        .map_err(|_| fail("cleanup_interval"))?;
    if let Some(last) = bundle
        .reconciliation
        .iter()
        .map(|record| record.utc.unix_ns())
        .max()
    {
        if started + uncertainty <= last {
            return Err(fail("cleanup_before_reconciliation"));
        }
        if started - uncertainty <= last {
            return Err((Verdict::Blocked, "cleanup_reconciliation_order"));
        }
    }
    let fixtures: BTreeSet<_> = manifest
        .fixtures
        .iter()
        .map(|fixture| &fixture.fixture_id)
        .collect();
    let faults: BTreeSet<_> = bundle.faults.iter().map(|fault| &fault.fault_id).collect();
    let replicas: BTreeSet<_> = manifest
        .replicas
        .iter()
        .map(|replica| &replica.r#ref)
        .collect();
    let mut blocked = None;
    for (expected, entries, name) in [
        (fixtures, &witness.fixtures, "cleanup_fixture_coverage"),
        (faults, &witness.faults, "cleanup_fault_coverage"),
        (replicas, &witness.replicas, "cleanup_replica_coverage"),
    ] {
        let mut seen = BTreeSet::new();
        for entry in entries {
            if !expected.contains(&entry.reference) || !seen.insert(&entry.reference) {
                return Err(fail(name));
            }
            match entry.status {
                CleanupStatus::Restored => {}
                CleanupStatus::Failed => return Err(fail("cleanup_restoration_failed")),
                CleanupStatus::Unavailable => {
                    blocked.get_or_insert("cleanup_restoration_unavailable");
                }
            }
            if let Err(outcome) = artifact_outcome(root, &entry.evidence, "cleanup_entry_artifact")
            {
                if outcome.0 == Verdict::Fail {
                    return Err(outcome);
                }
                blocked.get_or_insert(outcome.1);
            }
        }
        if seen.len() != expected.len() {
            blocked.get_or_insert(name);
        }
    }
    if !witness.lane_clean || !witness.other_lanes_preserved {
        return Err(fail("cleanup_lane_state"));
    }
    blocked.map_or(Ok(()), |reason| Err((Verdict::Blocked, reason)))
}

/// Verify the exact PE static and compiled command results on the candidate.
pub(super) fn physical_gates(root: &Path, bundle: &EvidenceBundle) -> Check {
    let (record, artifact) = match read::<GateRecord>(root, GATES_FILE) {
        Ok(Some(record)) => record,
        Ok(None) => return missing("physical_gates"),
        Err(_) => return check("physical_gates", Err(fail("invalid_gate_record")), None),
    };
    let outcome = verify_gates(root, bundle, &record);
    let mut check = check("physical_gates", outcome, Some(&artifact));
    check
        .evidence_refs
        .extend(record.commands.iter().map(|command| command.log.clone()));
    check
}

fn verify_gates(
    root: &Path,
    bundle: &EvidenceBundle,
    record: &GateRecord,
) -> Result<(), (Verdict, &'static str)> {
    let manifest = &bundle.manifest;
    if record.schema_version != manifest.schema_version
        || record.run_id != manifest.run_id
        || record.manifest_sha256 != bundle.manifest_sha256
        || record.candidate_commit != manifest.candidate_commit
    {
        return Err(fail("gate_scope_mismatch"));
    }
    if !matches!(record.witness.source, Source::Operator | Source::Validator) {
        return Err(fail("gate_source"));
    }
    artifact_outcome(root, &record.witness.artifact, "gate_source_artifact")?;
    let mut seen = BTreeSet::new();
    let mut blocked = None;
    for command in &record.commands {
        let Some((_, argv, counts_tests)) = REQUIRED_GATES
            .iter()
            .find(|(gate, _, _)| *gate == command.gate.as_str())
        else {
            return Err(fail("gate_unknown_command"));
        };
        if !seen.insert(command.gate.as_str())
            || command
                .argv
                .iter()
                .map(String::as_str)
                .ne(argv.iter().copied())
            || command.source_commit != manifest.candidate_commit
        {
            return Err(fail("gate_command_identity"));
        }
        if command.exit_code.get() != 0 {
            return Err(fail("gate_command_failed"));
        }
        let executed = command.executed_tests.map(UInt::get);
        if *counts_tests && executed.is_none_or(|count| count == 0) {
            return Err(fail("gate_executed_no_tests"));
        }
        if !*counts_tests && (executed.is_some() || command.ignored_tests.is_some()) {
            return Err(fail("gate_command_identity"));
        }
        if let Err(outcome) = artifact_outcome(root, &command.log, "gate_log_artifact") {
            if outcome.0 == Verdict::Fail {
                return Err(outcome);
            }
            blocked.get_or_insert(outcome.1);
        }
    }
    if seen.len() != REQUIRED_GATES.len() {
        blocked.get_or_insert("gate_command_missing");
    }
    blocked.map_or(Ok(()), |reason| Err((Verdict::Blocked, reason)))
}

#[cfg(test)]
mod tests;
