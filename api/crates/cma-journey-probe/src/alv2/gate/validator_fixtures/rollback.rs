use super::fixture;
use crate::alv2::{
    evidence::{digest, CausalScope, VerifiedCausalProof},
    reconcile::rollback_order_with_proofs,
    types::{Artifact, Clock, Event, Source, Verdict},
};
use std::fs;

struct Rollback {
    fencing: Event,
    quiescence: Event,
    commit: Event,
    clocks: [Clock; 3],
    scope: CausalScope,
}

impl Rollback {
    fn new(quiescence: (u128, u128), commit: (u128, u128)) -> Self {
        fn event(clock: &str, source: Source, (ns, uncertainty): (u128, u128)) -> Event {
            let at = fixture::stamp(
                clock,
                &format!("2026-01-01T00:00:00.{ns:09}Z"),
                None,
                uncertainty,
            );
            let mut witness = fixture::witness(clock, source);
            witness.at = at.clone();
            Event { at, witness }
        }
        let manifest = fixture::manifest();
        Self {
            fencing: event("fence", Source::MongoMajority, (11, 1)),
            quiescence: event("physical", Source::Runtime, quiescence),
            commit: event("commit", Source::MongoMajority, commit),
            clocks: [
                fixture::clock("fence", Source::MongoMajority),
                fixture::clock("physical", Source::Runtime),
                fixture::clock("commit", Source::MongoMajority),
            ],
            scope: CausalScope {
                candidate_commit: manifest.candidate_commit,
                run_id: manifest.run_id,
                manifest_sha256: digest(b"rollback manifest"),
                case_id: fixture::id("revive-timeout"),
                sample_id: fixture::id("rollback-sample"),
                subject_ref: fixture::id("sandbox"),
                operation_ref: fixture::id("revive"),
                generation: fixture::uint(1),
                fence: fixture::uint(2),
            },
        }
    }

    fn verdict(&self, proof: Option<&VerifiedCausalProof>) -> Verdict {
        rollback_order_with_proofs(
            &self.fencing,
            &self.quiescence,
            &self.commit,
            &self.clocks,
            &self.scope,
            [None, proof],
        )
    }
}

#[test]
fn f39_disjoint_rollback_intervals_prove_physical_before_commit() {
    let observed = Rollback::new((14, 1), (17, 1));
    assert_eq!(observed.verdict(None), Verdict::Pass);
}

#[test]
fn f40_overlapping_rollback_intervals_require_a_causal_receipt() {
    let observed = Rollback::new((15, 2), (17, 1));
    assert_eq!(observed.verdict(None), Verdict::Blocked);
}

#[test]
fn f41_rollback_commit_before_quiescence_fails() {
    let observed = Rollback::new((14, 1), (11, 1));
    assert_eq!(observed.verdict(None), Verdict::Fail);
}

#[test]
fn f42_exact_proof_to_commit_receipt_resolves_clock_ambiguity() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let observed = Rollback::new((15, 2), (17, 1));
    fs::create_dir(root.join("artifacts")).unwrap();
    for mark in [&observed.quiescence, &observed.commit] {
        fs::write(
            root.join(&mark.witness.artifact.path),
            mark.witness.source_ref.as_str(),
        )
        .unwrap();
    }
    let receipt = serde_json::to_vec(&serde_json::json!({
        "scope": observed.scope,
        "predecessor": observed.quiescence.witness.artifact,
        "successor": observed.commit.witness.artifact,
        "source": observed.commit.witness.source,
        "source_ref": observed.commit.witness.source_ref,
        "at": observed.commit.at,
    }))
    .unwrap();
    let reference = Artifact {
        path: "artifacts/causal-receipt.json".into(),
        sha256: digest(&receipt),
        locator: Some(fixture::id("proof-to-commit")),
    };
    fs::write(root.join(&reference.path), receipt).unwrap();
    let proof =
        VerifiedCausalProof::read(root, &reference, &observed.scope, &observed.clocks).unwrap();
    assert_eq!(observed.verdict(None), Verdict::Blocked);
    assert_eq!(observed.verdict(Some(&proof)), Verdict::Pass);

    let mut different_operation = observed;
    different_operation.scope.operation_ref = fixture::id("different-revive");
    assert_eq!(different_operation.verdict(Some(&proof)), Verdict::Fail);
}
