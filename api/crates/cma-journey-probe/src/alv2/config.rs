//! Private configuration for a finite qualification run.
mod preflight;
use super::{
    evidence::{decode, digest, validate_manifest, Error, Result},
    types::*,
};
pub use preflight::{IndexObservation, MigrationEvidence, OperatorStatus};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FiniteConfig {
    pub manifest: Manifest,
    pub evidence_directory: PathBuf,
    pub preflight_artifact_directory: PathBuf,
    pub endpoints: Vec<ReplicaEndpoint>,
    pub credentials: Vec<FixtureCredential>,
    pub request_timeout_ms: UInt,
    pub imported_bundle: Option<ImportedBundle>,
    #[serde(default)]
    pub original_submissions: Vec<Artifact>,
}

/// Immutable input file digests independently supplied by authorized intake.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedBundle {
    pub directory: PathBuf,
    pub input_digests: Vec<FileDigest>,
}

impl ImportedBundle {
    pub fn read(&self, manifest: &Manifest) -> Result<super::evidence::EvidenceBundle> {
        require(self.directory.is_absolute(), "private import scope")?;
        let bundle = super::evidence::EvidenceBundle::read(&self.directory)?;
        require(&bundle.manifest == manifest, "import candidate manifest")?;
        require(
            self.input_digests.len() == bundle.input_digests.len()
                && bundle
                    .input_digests
                    .iter()
                    .all(|digest| self.input_digests.contains(digest)),
            "independently pinned input digests",
        )?;
        Ok(bundle)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplicaEndpoint {
    pub replica_ref: Id,
    pub origin: Url,
    pub process_ref: Id,
    pub identity_ref: Artifact,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureCredential {
    pub fixture_id: Id,
    pub owner_ref: Id,
    pub bearer_file: PathBuf,
}

/// A candidate's readiness and concrete per-replica binding must be supplied
/// by the authorized observer in the digest-pinned preflight artifact.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReplicaIdentity {
    pub locator: Id,
    pub operator_ref: Id,
    pub origin_sha256: Sha,
    pub observation_public_key: Sha,
    pub run_id: Id,
    pub candidate_commit: Commit,
    pub lane: Lane,
    pub replica_ref: Id,
    pub process_ref: Id,
    pub image_digest: Sha,
    pub ready: bool,
}

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(message))
    }
}

impl FiniteConfig {
    pub fn read(path: &Path) -> Result<Self> {
        private_file(path)?;
        let config: Self = decode(&crate::config::bounded_read(path, 16 * 1024 * 1024)?)?;
        config.validate()?;
        Ok(config)
    }

    pub fn create_sink(&self) -> Result<super::evidence::EvidenceSink> {
        self.validate()?;
        let sink = if let Some(imported) = &self.imported_bundle {
            let bytes = crate::config::bounded_read(
                &imported.directory.join("manifest.json"),
                16 * 1024 * 1024,
            )?;
            let bundle = imported.read(&self.manifest)?;
            if super::evidence::digest(&bytes) != bundle.manifest_sha256 {
                return Err(Error::Invalid("changed import manifest"));
            }
            super::evidence::EvidenceSink::create_from_manifest_bytes(
                &self.evidence_directory,
                &bytes,
            )?
        } else {
            super::evidence::EvidenceSink::create(&self.evidence_directory, &self.manifest)?
        };
        sink.import_manifest_artifacts(&self.preflight_artifact_directory)?;
        Ok(sink)
    }

    pub(crate) fn replica_identity(&self, endpoint: &ReplicaEndpoint) -> Result<ReplicaIdentity> {
        let replica = self
            .manifest
            .replicas
            .iter()
            .find(|replica| replica.r#ref == endpoint.replica_ref)
            .ok_or(Error::Invalid("unknown replica"))?;
        let identity =
            preflight::read_replica(&self.preflight_artifact_directory, &endpoint.identity_ref)?;
        preflight::validate_replica(&self.manifest, replica, &identity)?;
        require(
            identity.origin_sha256 == digest(endpoint.origin.as_str().as_bytes())
                && identity.process_ref == endpoint.process_ref,
            "replica origin and process attestation",
        )?;
        Ok(identity)
    }

    pub(crate) fn original_submission(
        &self,
        fixture: &Id,
        operation: &Id,
    ) -> Result<super::client::OriginalSubmission> {
        let mut matches = Vec::new();
        for artifact in &self.original_submissions {
            let original: super::client::OriginalSubmission =
                preflight::pinned(&self.preflight_artifact_directory, artifact)?;
            if &original.fixture_id == fixture && &original.operation_ref == operation {
                require(
                    artifact.locator.as_ref() == Some(&original.locator)
                        && original.candidate_commit == self.manifest.candidate_commit
                        && original.lane == self.manifest.lane
                        && original.run_id == self.manifest.run_id
                        && original.operator_ref == self.manifest.operator_ref
                        && self.manifest.replicas.iter().any(|replica| {
                            replica.r#ref == original.replica_ref
                                && replica.process_ref == original.process_ref
                        }),
                    "original submission provenance",
                )?;
                matches.push(original);
            }
        }
        require(
            matches.len() == 1,
            "independently observed original submission",
        )?;
        Ok(matches.pop().expect("one original submission"))
    }

    pub fn validate(&self) -> Result<()> {
        validate_candidate(&self.manifest)?;
        require(
            (1..=300_000).contains(&self.request_timeout_ms.get()),
            "request timeout",
        )?;
        require(
            self.evidence_directory.is_absolute()
                && self.preflight_artifact_directory.is_absolute(),
            "private evidence scope",
        )?;
        super::evidence::verify_manifest_artifacts(
            &self.preflight_artifact_directory,
            &self.manifest,
        )?;
        preflight::validate_preflight_artifacts(
            &self.preflight_artifact_directory,
            &self.manifest,
        )?;
        if let Some(imported) = &self.imported_bundle {
            imported.read(&self.manifest)?;
        }
        let replicas: BTreeSet<_> = self.endpoints.iter().map(|e| &e.replica_ref).collect();
        require(
            replicas.len() == self.endpoints.len()
                && replicas == self.manifest.replicas.iter().map(|r| &r.r#ref).collect(),
            "replica endpoint coverage",
        )?;
        require(
            replicas == self.manifest.preflight.endpoint_refs.iter().collect(),
            "endpoint scope",
        )?;
        let origins: BTreeSet<_> = self.endpoints.iter().map(|e| e.origin.as_str()).collect();
        require(origins.len() == replicas.len(), "distinct replica origins")?;
        for endpoint in &self.endpoints {
            let replica = self
                .manifest
                .replicas
                .iter()
                .find(|r| r.r#ref == endpoint.replica_ref)
                .expect("replica coverage");
            require(
                replica.process_ref == endpoint.process_ref
                    && replica.build_ref == endpoint.identity_ref
                    && valid_origin(&endpoint.origin),
                "endpoint provenance",
            )?;
            self.replica_identity(endpoint)?;
        }
        let fixtures: BTreeSet<_> = self
            .credentials
            .iter()
            .map(|credential| &credential.fixture_id)
            .collect();
        require(
            fixtures.len() == self.credentials.len()
                && fixtures
                    == self
                        .manifest
                        .fixtures
                        .iter()
                        .map(|fixture| &fixture.fixture_id)
                        .collect(),
            "credential fixture coverage",
        )?;
        for credential in &self.credentials {
            let fixture = self
                .manifest
                .fixtures
                .iter()
                .find(|fixture| fixture.fixture_id == credential.fixture_id)
                .expect("fixture coverage");
            require(
                credential.owner_ref == fixture.owner_ref && credential.bearer_file.is_absolute(),
                "credential fixture scope",
            )?;
            private_file(&credential.bearer_file)?;
            crate::config::secret(&credential.bearer_file)
                .map_err(|_| Error::Invalid("fixture credential"))?;
        }
        Ok(())
    }
}

pub fn verify_candidate_artifacts(root: &Path, manifest: &Manifest) -> Result<()> {
    preflight::validate_preflight_artifacts(root, manifest)
}

pub fn validate_candidate(manifest: &Manifest) -> Result<()> {
    validate_manifest(manifest)?;
    let preflight = &manifest.preflight;
    require(
        preflight.status == PreflightStatus::Ready
            && preflight.mongo_replica_set
            && preflight.runtime_contract.get() == 4,
        "candidate preflight",
    )?;
    require(
        matches!(
            (manifest.lane, preflight.phase),
            (Lane::LocalCmaV2, CandidatePhase::CandidatePhase2)
                | (Lane::Staging, CandidatePhase::StagingCandidate)
        ),
        "candidate lane",
    )?;
    for role in [
        ImageRole::Am,
        ImageRole::JourneyProbe,
        ImageRole::RuntimeStandard,
        ImageRole::RuntimeDesktop,
    ] {
        let mut images = manifest.images.iter().filter(|image| image.role == role);
        let image = images
            .next()
            .ok_or(Error::Invalid("required candidate image"))?;
        let expected_sha = if role == ImageRole::JourneyProbe {
            &manifest.runner_sha
        } else {
            &manifest.candidate_commit
        };
        require(
            images.next().is_none() && &image.source_commit == expected_sha,
            "candidate image identity",
        )?;
        if matches!(role, ImageRole::RuntimeStandard | ImageRole::RuntimeDesktop) {
            require(
                image.runtime_contract.is_some_and(|v| v.get() == 4),
                "runtime contract",
            )?;
        }
        if role == ImageRole::Am {
            require(
                manifest.replicas.iter().all(|replica| {
                    replica.image_digest == image.digest
                        && replica.cpu_capacity_millicores.get() > 0
                        && replica.memory_limit_bytes.get() > 0
                }),
                "actual AM image",
            )?;
        }
    }
    require(
        manifest.namespaces.control != manifest.namespaces.sandbox
            && preflight.endpoint_refs.len() == manifest.replicas.len()
            && preflight.endpoint_refs.iter().collect::<BTreeSet<_>>()
                == manifest
                    .replicas
                    .iter()
                    .map(|replica| &replica.r#ref)
                    .collect(),
        "private candidate scope",
    )?;
    Ok(())
}

fn private_file(path: &Path) -> Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    require(metadata.is_file(), "private file type")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        require(
            metadata.permissions().mode() & 0o077 == 0,
            "private file permissions",
        )?;
    }
    Ok(())
}

pub(crate) fn valid_origin(url: &Url) -> bool {
    crate::config::secure_url(url) && url.path() == "/" && url.query().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alv2::evidence::tests::{manifest, uint};

    #[test]
    fn candidate_identity_and_private_scope_are_required() {
        let mut manifest = manifest();
        assert!(validate_candidate(&manifest).is_ok());
        manifest.preflight.runtime_contract = uint(3);
        assert!(validate_candidate(&manifest).is_err());
        manifest.preflight.runtime_contract = uint(4);
        manifest
            .images
            .retain(|image| image.role != ImageRole::RuntimeDesktop);
        assert!(validate_candidate(&manifest).is_err());
        let mut manifest = crate::alv2::evidence::tests::manifest();
        manifest.namespaces.sandbox = manifest.namespaces.control.clone();
        assert!(validate_candidate(&manifest).is_err());
        assert!(!valid_origin(
            &Url::parse("https://example.invalid/path").unwrap()
        ));
        assert!(!valid_origin(
            &Url::parse("https://user@example.invalid/").unwrap()
        ));
    }
}
