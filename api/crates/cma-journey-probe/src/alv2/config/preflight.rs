use super::{require, ReplicaIdentity};
use crate::alv2::{
    evidence::{artifact_path, decode, digest, Error, Result},
    types::*,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MigrationEvidence {
    pub locator: Id,
    pub candidate_commit: Commit,
    pub lane: Lane,
    pub run_id: Id,
    pub mongo_db: Id,
    pub replica_set: bool,
    pub majority_confirmed: bool,
    pub migration_id: Id,
    pub expected_checksum: Sha,
    pub completion_checksum: Sha,
    pub attempt_checksum: Sha,
    pub attempt_ref: Id,
    pub completion_attempt_ref: Id,
    pub attempt_fence: UInt,
    pub completion_fence: UInt,
    pub attempt_completed: bool,
    pub indexes: Vec<IndexObservation>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IndexObservation {
    pub collection: Id,
    pub keys: Vec<Id>,
    pub directions: Vec<Int>,
    pub unique: bool,
    pub partial_turn_sequence: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorStatus {
    pub locator: Id,
    pub operator_ref: Id,
    pub candidate_commit: Commit,
    pub lane: Lane,
    pub run_id: Id,
    pub phase: CandidatePhase,
    pub lane_scope_ref: Id,
    pub ready: bool,
    pub batch_renewal_override: Unset,
    pub runtime_contract: UInt,
    pub ready_replicas: Vec<Id>,
    pub standard_digest: Sha,
    pub desktop_digest: Sha,
}

pub(super) fn pinned<T: serde::de::DeserializeOwned>(
    root: &Path,
    artifact: &Artifact,
) -> Result<T> {
    let path = artifact_path(root, artifact)?;
    let bytes = crate::config::bounded_read(&path, 1024 * 1024)?;
    require(
        digest(&bytes) == artifact.sha256,
        "preflight artifact digest",
    )?;
    decode(&bytes)
}

pub fn validate_migration(manifest: &Manifest, receipt: &MigrationEvidence) -> Result<()> {
    let matching = manifest.preflight.migration_ref.locator.as_ref() == Some(&receipt.locator)
        && receipt.candidate_commit == manifest.candidate_commit
        && receipt.run_id == manifest.run_id
        && receipt.lane == manifest.lane
        && receipt.mongo_db == manifest.mongo_db;
    require(
        matching
            && receipt.replica_set
            && receipt.majority_confirmed
            && receipt.attempt_completed
            && receipt.migration_id.as_str() == "atomic-lifecycle-v2-convergence-safety"
            && receipt.expected_checksum == receipt.completion_checksum
            && receipt.expected_checksum == receipt.attempt_checksum
            && receipt.attempt_ref == receipt.completion_attempt_ref
            && receipt.attempt_fence == receipt.completion_fence
            && receipt.attempt_fence.get() > 0,
        "migration completion evidence",
    )?;
    // These are the exact ascending key sequences and options verified at AM startup.
    let expected = [
        ("outbox_debts", &["debt_key"][..], true, false),
        (
            "outbox_debts",
            &["status", "shard_id", "next_attempt_at_ms"][..],
            false,
            false,
        ),
        (
            "outbox_debts",
            &["status", "created_at_ms"][..],
            false,
            false,
        ),
        (
            "agent_log",
            &["agent_id", "turn_id", "seq_no"][..],
            true,
            true,
        ),
    ];
    for (collection, keys, unique, partial) in expected {
        require(
            receipt.indexes.iter().any(|index| {
                index.collection.as_str() == collection
                    && index.keys.iter().map(Id::as_str).eq(keys.iter().copied())
                    && index.directions.len() == keys.len()
                    && index
                        .directions
                        .iter()
                        .all(|direction| direction.get() == 1)
                    && index.unique == unique
                    && index.partial_turn_sequence == partial
            }),
            "required migration index observation",
        )?;
    }
    Ok(())
}

pub fn validate_operator_status(manifest: &Manifest, status: &OperatorStatus) -> Result<()> {
    let matching = manifest.preflight.operator_status_ref.locator.as_ref() == Some(&status.locator)
        && status.operator_ref == manifest.operator_ref
        && status.candidate_commit == manifest.candidate_commit
        && status.run_id == manifest.run_id
        && status.lane == manifest.lane
        && status.phase == manifest.preflight.phase
        && status.lane_scope_ref == manifest.preflight.lane_scope_ref;
    let ready_replicas = status.ready_replicas.iter().collect::<BTreeSet<_>>();
    require(
        matching
            && status.ready
            && status.runtime_contract.get() == 4
            && status.batch_renewal_override == Unset::Unset
            && ready_replicas.len() == status.ready_replicas.len()
            && ready_replicas
                == manifest
                    .replicas
                    .iter()
                    .map(|replica| &replica.r#ref)
                    .collect(),
        "operator readiness evidence",
    )?;
    for (role, expected) in [
        (ImageRole::RuntimeStandard, &status.standard_digest),
        (ImageRole::RuntimeDesktop, &status.desktop_digest),
    ] {
        require(
            manifest
                .images
                .iter()
                .any(|image| image.role == role && &image.digest == expected),
            "operator actual runtime image",
        )?;
    }
    Ok(())
}

pub(super) fn validate_replica(
    manifest: &Manifest,
    replica: &Replica,
    identity: &ReplicaIdentity,
) -> Result<()> {
    require(
        identity.run_id == manifest.run_id
            && identity.candidate_commit == manifest.candidate_commit
            && identity.lane == manifest.lane
            && identity.operator_ref == manifest.operator_ref
            && replica.build_ref.locator.as_ref() == Some(&identity.locator)
            && identity.replica_ref == replica.r#ref
            && identity.process_ref == replica.process_ref
            && identity.image_digest == replica.image_digest
            && identity.ready,
        "replica process attestation",
    )
}

pub(super) fn read_replica(root: &Path, artifact: &Artifact) -> Result<ReplicaIdentity> {
    pinned(root, artifact)
}

pub(super) fn validate_preflight_artifacts(root: &Path, manifest: &Manifest) -> Result<()> {
    validate_migration(manifest, &pinned(root, &manifest.preflight.migration_ref)?)?;
    validate_operator_status(
        manifest,
        &pinned(root, &manifest.preflight.operator_status_ref)?,
    )?;
    for replica in &manifest.replicas {
        let identity = read_replica(root, &replica.build_ref)?;
        validate_replica(manifest, replica, &identity)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alv2::evidence::tests::{id, manifest, migration, operator_status};

    #[test]
    fn actual_migration_index_and_operator_receipts_are_required() {
        let manifest = manifest();
        let mut receipt = migration(&manifest);
        assert!(validate_migration(&manifest, &receipt).is_ok());
        receipt.indexes[0].unique = false;
        assert!(validate_migration(&manifest, &receipt).is_err());
        receipt = migration(&manifest);
        receipt.attempt_ref = id("another-attempt");
        assert!(validate_migration(&manifest, &receipt).is_err());
        let mut status = operator_status(&manifest);
        assert!(validate_operator_status(&manifest, &status).is_ok());
        status.ready_replicas[0] = id("other-replica");
        assert!(validate_operator_status(&manifest, &status).is_err());
        status = operator_status(&manifest);
        status.desktop_digest = digest(b"wrong runtime");
        assert!(validate_operator_status(&manifest, &status).is_err());
    }
}
