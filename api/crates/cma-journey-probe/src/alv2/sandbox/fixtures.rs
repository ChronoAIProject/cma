use crate::alv2::{
    evidence::{
        digest,
        source::{reconcile_claim, ClockCalibration, ObservationScope, SourceRecord},
        tests::{artifact, clock, manifest, stamp},
    },
    types::{Artifact, Clock, Manifest, Reconcile, Source, Witness},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

pub(super) const UTC: &str = "2026-01-01T00:00:00Z";

const SOURCE_CLOCKS: [(Source, &str); 6] = [
    (Source::Runner, "runner"),
    (Source::MongoMajority, "mongo"),
    (Source::Runtime, "runtime"),
    (Source::K8sOperator, "operator"),
    (Source::NyxidAudit, "nyxid"),
    (Source::CmaegAudit, "gateway"),
];

pub(super) fn manifest_with_source_clocks(root: &Path) -> Manifest {
    let mut manifest = manifest();
    let mut clocks: Vec<_> = SOURCE_CLOCKS
        .into_iter()
        .map(|(source, name)| clock(name, source))
        .collect();
    for clock in &mut clocks {
        let locator = clock.calibration_ref.locator.clone().unwrap();
        let calibration = ClockCalibration::for_clock(&manifest, clock, locator);
        write_artifact(
            root,
            &mut clock.calibration_ref,
            &serde_json::to_vec(&calibration).unwrap(),
        );
    }
    manifest.clocks = clocks;
    manifest
}

pub(super) fn witness(reference: &str, source: Source, nanos_since_midnight: u128) -> Witness {
    let (_, name) = SOURCE_CLOCKS
        .iter()
        .find(|(clock_source, _)| *clock_source == source)
        .unwrap();
    witness_for_clock(reference, &clock(name, source), nanos_since_midnight)
}

pub(super) fn witness_for_clock(
    reference: &str,
    clock: &Clock,
    nanos_since_midnight: u128,
) -> Witness {
    let second = nanos_since_midnight / 1_000_000_000;
    let fraction = nanos_since_midnight % 1_000_000_000;
    assert!(second < 60);
    let utc = format!("2026-01-01T00:00:{second:02}.{fraction:09}Z");
    Witness {
        source: clock.source,
        source_ref: clock.incarnation_ref.clone(),
        at: stamp(
            clock.id.as_str(),
            &utc,
            Some(nanos_since_midnight),
            clock.resolution_ns.max(clock.alignment_error_ns).get(),
        ),
        artifact: artifact(reference),
    }
}

pub(super) fn bind_source(
    root: &Path,
    scope: &ObservationScope,
    witness: &mut Witness,
    claims: BTreeMap<String, Value>,
) {
    let source = SourceRecord {
        locator: witness.artifact.locator.clone().unwrap(),
        scope: scope.clone(),
        source: witness.source,
        source_ref: witness.source_ref.clone(),
        observed_at: witness.at.clone(),
        claims,
    };
    write_artifact(
        root,
        &mut witness.artifact,
        &serde_json::to_vec(&source).unwrap(),
    );
}

pub(super) fn bind_reconciliation(root: &Path, scope: &ObservationScope, record: &mut Reconcile) {
    let mut claims = BTreeMap::from([(
        format!("reconcile:{}", record.reconcile_id),
        reconcile_claim(record),
    )]);
    claims.extend(
        record
            .facts
            .iter()
            .map(|(key, fact)| (format!("fact:{key}"), json!(fact.value))),
    );
    bind_source(root, scope, &mut record.witness, claims);
    for fact in record.facts.values_mut() {
        fact.witness = record.witness.clone();
    }
}

pub(super) fn write_artifact(root: &Path, artifact: &mut Artifact, bytes: &[u8]) {
    let target = root.join(&artifact.path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, bytes).unwrap();
    artifact.sha256 = digest(bytes);
}
