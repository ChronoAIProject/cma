//! Immutable finite-suite inputs and exact elapsed-time computation.
mod clock;
mod encoding;
pub mod source;
mod validation;

pub use clock::{
    causal_order, sample_latency, validate_stamp, CausalScope, Elapsed, VerifiedCausalProof,
};
pub use encoding::decode;
pub use validation::validate_manifest;

use super::types::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid evidence: {0}")]
    Invalid(&'static str),
    #[error("invalid JSONL record in {file} at line {line}: {reason}")]
    JsonLine {
        file: &'static str,
        line: usize,
        reason: &'static str,
    },
    #[error("evidence I/O failed: {0:?}")]
    Io(std::io::ErrorKind),
}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.kind())
    }
}
pub type Result<T> = std::result::Result<T, Error>;

const FILES: [&str; 4] = [
    "manifest.json",
    "samples.jsonl",
    "faults.jsonl",
    "reconcile.jsonl",
];
const MAX_INPUT: usize = 256 * 1024 * 1024;

pub fn digest(bytes: &[u8]) -> Sha {
    Sha::new(format!("{:x}", Sha256::digest(bytes))).expect("SHA-256")
}

pub fn artifact_path(root: &Path, artifact: &Artifact) -> Result<PathBuf> {
    let value = &artifact.path;
    let path = Path::new(value);
    if value.len() > 256
        || !value
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b"_-".contains(b))
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
        || value
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(Error::Invalid("artifact path"));
    }
    let root = root.canonicalize()?;
    let path = root.join(path).canonicalize()?;
    if !path.starts_with(&root) || !path.is_file() {
        return Err(Error::Invalid("artifact outside bundle"));
    }
    Ok(path)
}

pub fn verify_artifact(root: &Path, artifact: &Artifact) -> Result<()> {
    let path = artifact_path(root, artifact)?;
    let bytes = crate::config::bounded_read(&path, MAX_INPUT)?;
    if digest(&bytes) != artifact.sha256 {
        return Err(Error::Invalid("artifact digest"));
    }
    Ok(())
}

pub fn verify_manifest_artifacts(root: &Path, manifest: &Manifest) -> Result<()> {
    let mut artifacts = BTreeMap::new();
    validation::scan_artifacts(manifest, &mut artifacts)?;
    for artifact in artifacts.values() {
        verify_artifact(root, artifact)?;
    }
    Ok(())
}

fn import_artifact(source: &Path, destination: &Path, artifact: &Artifact) -> Result<()> {
    let source_path = artifact_path(source, artifact)?;
    let bytes = crate::config::bounded_read(&source_path, MAX_INPUT)?;
    if digest(&bytes) != artifact.sha256 {
        return Err(Error::Invalid("changed import artifact"));
    }
    if FILES.contains(&artifact.path.as_str())
        || matches!(artifact.path.as_str(), "checksums.txt" | "summary.json")
    {
        return Err(Error::Invalid("reserved artifact path"));
    }
    let mut parent = destination.to_path_buf();
    let relative = Path::new(&artifact.path);
    for component in relative
        .parent()
        .ok_or(Error::Invalid("import artifact path"))?
        .components()
    {
        parent.push(component);
        match fs::symlink_metadata(&parent) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(Error::Invalid("import destination scope")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut builder = fs::DirBuilder::new();
                #[cfg(unix)]
                builder.mode(0o700);
                builder.create(&parent)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    let target = destination.join(relative);
    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_file() => return verify_artifact(destination, artifact),
        Ok(_) => return Err(Error::Invalid("import destination file type")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let mut file = create_file(destination, &artifact.path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(())
}

fn input(root: &Path, name: &str) -> Result<Vec<u8>> {
    let path = root.join(name);
    if !fs::symlink_metadata(&path)?.file_type().is_file() {
        return Err(Error::Invalid("input file type"));
    }
    Ok(crate::config::bounded_read(&path, MAX_INPUT)?)
}

fn create_file(root: &Path, name: &str) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    Ok(options.open(root.join(name))?)
}

#[derive(Debug)]
pub struct EvidenceBundle {
    pub manifest: Manifest,
    pub manifest_sha256: Sha,
    pub samples: Vec<Sample>,
    pub faults: Vec<Fault>,
    pub reconciliation: Vec<Reconcile>,
    pub input_digests: Vec<FileDigest>,
}

impl EvidenceBundle {
    pub fn read(directory: impl AsRef<Path>) -> Result<Self> {
        let directory = directory.as_ref();
        let manifest_bytes = input(directory, FILES[0])?;
        let samples_bytes = input(directory, FILES[1])?;
        let faults_bytes = input(directory, FILES[2])?;
        let reconcile_bytes = input(directory, FILES[3])?;
        let manifest = decode(&manifest_bytes)?;
        validate_manifest(&manifest)?;
        let mut bundle = Self {
            manifest,
            manifest_sha256: digest(&manifest_bytes),
            samples: encoding::jsonl(FILES[1], &samples_bytes)?,
            faults: encoding::jsonl(FILES[2], &faults_bytes)?,
            reconciliation: encoding::jsonl(FILES[3], &reconcile_bytes)?,
            input_digests: Vec::new(),
        };
        for (name, bytes, count) in [
            (FILES[0], &manifest_bytes, 1),
            (FILES[1], &samples_bytes, bundle.samples.len()),
            (FILES[2], &faults_bytes, bundle.faults.len()),
            (FILES[3], &reconcile_bytes, bundle.reconciliation.len()),
        ] {
            bundle.input_digests.push(FileDigest {
                path: Id::new(name).expect("input name"),
                sha256: digest(bytes),
                records: UInt::new(count as u64).map_err(|_| Error::Invalid("record count"))?,
            });
        }
        bundle.validate(directory)?;
        Ok(bundle)
    }

    pub fn case_result(&self, case_id: &Id) -> Option<OperationResult> {
        let sample = self
            .samples
            .iter()
            .find(|sample| &sample.case_id == case_id)?
            .clone();
        let faults = self
            .faults
            .iter()
            .filter(|fault| fault.sample_id == sample.sample_id)
            .cloned()
            .collect();
        let reconciliation = self
            .reconciliation
            .iter()
            .filter(|record| record.sample_id == sample.sample_id)
            .cloned()
            .collect();
        Some(OperationResult {
            sample,
            faults,
            reconciliation,
        })
    }

    pub fn missing_cases(&self) -> Vec<&PlanCase> {
        self.manifest
            .cases
            .iter()
            .filter(|case| {
                !self
                    .samples
                    .iter()
                    .any(|sample| sample.case_id == case.case_id)
            })
            .collect()
    }

    fn validate(&self, root: &Path) -> Result<()> {
        if self.manifest.preflight.status == PreflightStatus::Ready {
            super::config::verify_candidate_artifacts(root, &self.manifest)?;
        }
        let mut index = validation::Index::new(&self.manifest, &self.manifest_sha256);
        let mut resolver = source::Resolver::new(root);
        for clock in &self.manifest.clocks {
            resolver.clock(&self.manifest, clock)?;
        }
        let mut artifacts = BTreeMap::new();
        validation::scan_artifacts(&self.manifest, &mut artifacts)?;
        let mut linked_faults = BTreeSet::new();
        let mut linked_reconciliation = BTreeSet::new();
        for sample in &self.samples {
            let faults: Vec<_> = self
                .faults
                .iter()
                .filter(|fault| fault.sample_id == sample.sample_id)
                .collect();
            let records: Vec<_> = self
                .reconciliation
                .iter()
                .filter(|record| record.sample_id == sample.sample_id)
                .collect();
            index.insert(sample, &faults, &records, &mut resolver)?;
            linked_faults.extend(faults.iter().map(|fault| &fault.fault_id));
            linked_reconciliation.extend(records.iter().map(|record| &record.reconcile_id));
            validation::scan_artifacts(sample, &mut artifacts)?;
        }
        if linked_faults.len() != self.faults.len()
            || linked_reconciliation.len() != self.reconciliation.len()
        {
            return Err(Error::Invalid("orphan or duplicate record"));
        }
        for fault in &self.faults {
            validation::scan_artifacts(fault, &mut artifacts)?;
        }
        for record in &self.reconciliation {
            validation::scan_artifacts(record, &mut artifacts)?;
        }
        for artifact in artifacts.values() {
            verify_artifact(root, artifact)?;
        }
        Ok(())
    }
}

struct SinkState {
    samples: File,
    faults: File,
    reconcile: File,
    records: Vec<OperationResult>,
    closed: bool,
}
pub struct EvidenceSink {
    directory: PathBuf,
    manifest: Manifest,
    manifest_sha256: Sha,
    state: Mutex<SinkState>,
}

fn serialized<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| Error::Invalid("serialization"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

impl EvidenceSink {
    pub fn create(directory: impl AsRef<Path>, manifest: &Manifest) -> Result<Self> {
        let bytes = serialized(manifest)?;
        Self::create_from_manifest_bytes(directory, &bytes)
    }

    pub fn create_from_manifest_bytes(directory: impl AsRef<Path>, bytes: &[u8]) -> Result<Self> {
        let manifest = decode(bytes)?;
        validate_manifest(&manifest)?;
        let directory = directory.as_ref();
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(directory)?;
        let directory = directory.canonicalize()?;
        let mut manifest_file = create_file(&directory, FILES[0])?;
        manifest_file.write_all(bytes)?;
        manifest_file.sync_all()?;
        let state = SinkState {
            samples: create_file(&directory, FILES[1])?,
            faults: create_file(&directory, FILES[2])?,
            reconcile: create_file(&directory, FILES[3])?,
            records: Vec::new(),
            closed: false,
        };
        Ok(Self {
            directory,
            manifest,
            manifest_sha256: digest(bytes),
            state: Mutex::new(state),
        })
    }

    #[cfg(test)]
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn manifest_sha256(&self) -> &Sha {
        &self.manifest_sha256
    }

    pub fn import_manifest_artifacts(&self, source: &Path) -> Result<()> {
        let mut artifacts = BTreeMap::new();
        validation::scan_artifacts(&self.manifest, &mut artifacts)?;
        for artifact in artifacts.values() {
            import_artifact(source, &self.directory, artifact)?;
        }
        Ok(())
    }

    pub fn import_case_artifacts(&self, source: &Path, result: &OperationResult) -> Result<()> {
        let mut artifacts = BTreeMap::new();
        validation::scan_artifacts(&result.sample, &mut artifacts)?;
        validation::scan_artifacts(&result.faults, &mut artifacts)?;
        validation::scan_artifacts(&result.reconciliation, &mut artifacts)?;
        for artifact in artifacts.values() {
            import_artifact(source, &self.directory, artifact)?;
        }
        Ok(())
    }

    pub fn append(&self, result: &OperationResult) -> Result<()> {
        let mut state = self.state.lock().map_err(|_| Error::Invalid("sink lock"))?;
        if state.closed {
            return Err(Error::Invalid("closed evidence sink"));
        }
        let mut index = validation::Index::new(&self.manifest, &self.manifest_sha256);
        let mut resolver = source::Resolver::new(&self.directory);
        for clock in &self.manifest.clocks {
            resolver.clock(&self.manifest, clock)?;
        }
        for record in state.records.iter().chain(std::iter::once(result)) {
            index.insert(
                &record.sample,
                &record.faults.iter().collect::<Vec<_>>(),
                &record.reconciliation.iter().collect::<Vec<_>>(),
                &mut resolver,
            )?;
        }
        let mut artifacts = BTreeMap::new();
        validation::scan_artifacts(&result.sample, &mut artifacts)?;
        validation::scan_artifacts(&result.faults, &mut artifacts)?;
        validation::scan_artifacts(&result.reconciliation, &mut artifacts)?;
        for artifact in artifacts.values() {
            verify_artifact(&self.directory, artifact)?;
        }
        let sample = serialized(&result.sample)?;
        let faults = result
            .faults
            .iter()
            .map(serialized)
            .collect::<Result<Vec<_>>>()?;
        let reconciliations = result
            .reconciliation
            .iter()
            .map(serialized)
            .collect::<Result<Vec<_>>>()?;
        // A partial write leaves an independently detectable incomplete bundle and seals the sink.
        state.closed = true;
        for row in faults {
            state.faults.write_all(&row)?;
        }
        for row in reconciliations {
            state.reconcile.write_all(&row)?;
        }
        state.faults.sync_data()?;
        state.reconcile.sync_data()?;
        state.samples.write_all(&sample)?;
        state.samples.sync_data()?;
        state.records.push(result.clone());
        state.closed = false;
        Ok(())
    }

    pub fn finish(&self) -> Result<EvidenceBundle> {
        let mut state = self.state.lock().map_err(|_| Error::Invalid("sink lock"))?;
        state.closed = true;
        let bundle = EvidenceBundle::read(&self.directory)?;
        if !bundle.missing_cases().is_empty() {
            return Err(Error::Invalid("missing primary samples"));
        }
        Ok(bundle)
    }
}

#[cfg(test)]
pub fn sample_for_case(
    manifest: &Manifest,
    manifest_sha256: &Sha,
    case: &PlanCase,
    sample_id: Id,
    at: &Stamp,
    execution: Execution,
    reason_code: Id,
) -> Result<Sample> {
    let mono_ns = at
        .mono_ns
        .ok_or(Error::Invalid("primary sample monotonic clock"))?;
    Ok(Sample {
        schema_version: manifest.schema_version,
        run_id: manifest.run_id.clone(),
        manifest_sha256: manifest_sha256.clone(),
        case_id: case.case_id.clone(),
        sample_id,
        variant: case.variant.clone(),
        population: case.population.clone(),
        class: case.class,
        fixture_id: case.fixture_id.clone(),
        execution,
        reason_code,
        subjects: vec![],
        attempts: vec![],
        events: BTreeMap::new(),
        measurements: BTreeMap::new(),
        facts: BTreeMap::new(),
        metric_refs: vec![],
        fault_ids: vec![],
        reconcile_ids: vec![],
        raw_refs: vec![],
        row: case.row_id,
        utc: at.utc.clone(),
        mono_ns,
        elapsed_ms: None,
        ok: execution == Execution::Completed,
        subject_observations: vec![],
        observed_clocks: vec![],
    })
}

#[cfg(test)]
pub(crate) mod tests;
