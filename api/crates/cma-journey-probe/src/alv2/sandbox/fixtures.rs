use crate::alv2::{
    evidence::{
        digest,
        source::{ClockCalibration, ObservationScope, SourceRecord},
        tests::{artifact, clock, id, manifest, stamp},
    },
    types::{Artifact, Manifest, Source, Witness},
};
use serde_json::Value;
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
    let (_, clock) = SOURCE_CLOCKS
        .iter()
        .find(|(clock_source, _)| *clock_source == source)
        .unwrap();
    let second = nanos_since_midnight / 1_000_000_000;
    let fraction = nanos_since_midnight % 1_000_000_000;
    assert!(second < 60);
    let utc = format!("2026-01-01T00:00:{second:02}.{fraction:09}Z");
    Witness {
        source,
        source_ref: id(clock),
        at: stamp(clock, &utc, Some(nanos_since_midnight), 1),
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

fn write_artifact(root: &Path, artifact: &mut Artifact, bytes: &[u8]) {
    let target = root.join(&artifact.path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, bytes).unwrap();
    artifact.sha256 = digest(bytes);
}
