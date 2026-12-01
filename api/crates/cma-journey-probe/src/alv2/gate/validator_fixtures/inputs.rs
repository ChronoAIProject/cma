use super::fixture;
use crate::alv2::{
    evidence::{self, source::ClockCalibration, Error, EvidenceBundle, EvidenceSink},
    types::{Execution, OperationResult, PreflightStatus, Sample},
};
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
            ])
            .chain(&manifest.policy.deadline_interpretation_ref)
            .chain(&manifest.policy.cas_conflict_policy_ref);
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
            Execution::Completed,
            fixture::id("observed"),
        )
        .unwrap();
        let reference = fixture::artifact("raw-observation");
        fs::write(directory.join(&reference.path), b"raw-observation").unwrap();
        sample.raw_refs.push(reference);
        sink.append(&OperationResult {
            sample: sample.clone(),
            faults: vec![],
            reconciliation: vec![],
        })
        .unwrap();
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
