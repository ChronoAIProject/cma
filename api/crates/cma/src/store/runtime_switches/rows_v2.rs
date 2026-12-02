//! BSON contract for the next registry version in the existing settings collections.

use cma_runtime_policy::{
    versioned::{
        AcceptanceBinding, AcceptanceDecision, AcceptanceDecisions, AcceptanceKey,
        AcceptanceProfile, AcceptanceProjection, AcceptanceRegistry, AcceptanceVersion,
        RecordedSwitchDecision, ValidatedAcceptanceSnapshot,
    },
    Environment, EnvironmentContext, Revision, Scope, SwitchValues,
};
use layer2_core::{
    runtime_switches::{ChangeId, SwitchFailure},
    SubjectId,
};
use mongodb::bson::{self, DateTime, Document};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::rows::{operation_key, SINGLETON};

pub(super) const PROFILE: &str = "acceptance-v2";
pub(super) const DOCUMENT_VERSION: i32 = 2;
pub(super) const REGISTRY_VERSION: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ChangeReason {
    Adopt,
    Configure,
    RestoreDefault,
    Rollback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordedChange {
    pub(super) key: AcceptanceKey,
    pub(super) before: RecordedSwitchDecision,
    pub(super) after: RecordedSwitchDecision,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PolicyRow {
    #[serde(rename = "_id")]
    id: String,
    epoch: String,
    revision: i64,
    document_schema_version: i32,
    registry_version: i32,
    environment: String,
    profile: String,
    defaults_digest: String,
    legacy_overrides: SwitchValues,
    decisions: Vec<DecisionEntry>,
    updated_at: DateTime,
    last_change_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DecisionEntry {
    key: AcceptanceKey,
    decision: AcceptanceDecision,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReceiptRow {
    #[serde(rename = "_id")]
    id: String,
    epoch: String,
    revision: i64,
    document_schema_version: i32,
    registry_version: i32,
    environment: String,
    profile: String,
    defaults_digest: String,
    operation_id: String,
    actor: SubjectId,
    committed_at: DateTime,
    reason_code: ChangeReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue_number: Option<u32>,
    changes: Vec<RecordedChange>,
    request_digest: String,
}

pub(super) struct StoredPolicy {
    pub(super) snapshot: ValidatedAcceptanceSnapshot,
    pub(super) legacy_overrides: SwitchValues,
    pub(super) updated_at: DateTime,
    pub(super) last_change_id: Uuid,
}

pub(super) struct StoredReceipt {
    pub(super) id: ChangeId,
    pub(super) version: AcceptanceVersion,
    pub(super) environment: Environment,
    pub(super) actor: SubjectId,
    pub(super) committed_at: DateTime,
    pub(super) reason: ChangeReason,
    pub(super) issue_number: Option<u32>,
    pub(super) changes: Vec<RecordedChange>,
    pub(super) request_digest: String,
}

fn canonical_uuid(text: &str) -> Result<Uuid, SwitchFailure> {
    let parsed = Uuid::parse_str(text).map_err(|_| SwitchFailure::Malformed)?;
    if parsed.is_nil() || parsed.to_string() != text {
        return Err(SwitchFailure::Malformed);
    }
    Ok(parsed)
}

fn authority(
    epoch: &str,
    environment: &str,
    profile: &str,
) -> Result<AcceptanceBinding, SwitchFailure> {
    let environment = EnvironmentContext::from_marker(Some(environment)).environment();
    if profile != PROFILE || environment == Environment::Unknown {
        return Err(SwitchFailure::Malformed);
    }
    Ok(AcceptanceBinding {
        environment,
        profile: AcceptanceProfile::V2,
        scope: Scope::AgentManager,
        epoch: canonical_uuid(epoch)?,
    })
}

fn check_bson_version(document: &Document) -> Result<(), SwitchFailure> {
    if document.get_i64("revision").is_err()
        || document.get_i32("document_schema_version").ok() != Some(DOCUMENT_VERSION)
        || document.get_i32("registry_version").ok() != Some(REGISTRY_VERSION)
    {
        return Err(SwitchFailure::Malformed);
    }
    Ok(())
}

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn stored(document: Document) -> Result<StoredPolicy, SwitchFailure> {
    check_bson_version(&document)?;
    let row: PolicyRow =
        bson::deserialize_from_document(document).map_err(|_| SwitchFailure::Malformed)?;
    if row.id != SINGLETON
        || row.updated_at.timestamp_millis() < 0
        || row.document_schema_version != DOCUMENT_VERSION
        || row.registry_version != REGISTRY_VERSION
    {
        return Err(SwitchFailure::Malformed);
    }

    let binding = authority(&row.epoch, &row.environment, &row.profile)?;
    let revision = Revision::new(row.revision).ok_or(SwitchFailure::Malformed)?;
    let decisions = AcceptanceDecisions::try_from_entries(
        row.decisions
            .into_iter()
            .map(|entry| (entry.key, entry.decision)),
    )
    .map_err(|_| SwitchFailure::Malformed)?;
    let projection = AcceptanceProjection::from_authority(binding, revision, decisions, 0, false)
        .map_err(|_| SwitchFailure::Malformed)?;
    if projection.version.defaults_digest != row.defaults_digest {
        return Err(SwitchFailure::Malformed);
    }

    Ok(StoredPolicy {
        snapshot: projection
            .validate(binding)
            .map_err(|_| SwitchFailure::Malformed)?,
        legacy_overrides: row.legacy_overrides,
        updated_at: row.updated_at,
        last_change_id: canonical_uuid(&row.last_change_id)?,
    })
}

pub(super) fn receipt(document: Document) -> Result<StoredReceipt, SwitchFailure> {
    check_bson_version(&document)?;
    let row: ReceiptRow =
        bson::deserialize_from_document(document).map_err(|_| SwitchFailure::Malformed)?;
    let binding = authority(&row.epoch, &row.environment, &row.profile)?;
    let id = ChangeId {
        epoch: binding.epoch,
        operation_id: canonical_uuid(&row.operation_id)?,
    };
    if row.id != operation_key(id)
        || row.committed_at.timestamp_millis() < 0
        || row.issue_number == Some(0)
        || row.changes.is_empty()
        || row
            .changes
            .windows(2)
            .any(|pair| pair[0].key >= pair[1].key)
        || row.changes.iter().any(|change| {
            !change.before.agrees_with_override() || !change.after.agrees_with_override()
        })
        || !is_digest(&row.request_digest)
        || AcceptanceRegistry::defaults_digest(binding.environment).as_deref()
            != Some(row.defaults_digest.as_str())
    {
        return Err(SwitchFailure::Malformed);
    }

    // Receipt values are historical facts. The recorded profile digest survives
    // later profile changes without recomputing the before or after values.
    Ok(StoredReceipt {
        id,
        version: AcceptanceVersion {
            epoch: binding.epoch,
            revision: Revision::new(row.revision).ok_or(SwitchFailure::Malformed)?,
            document_schema_version: row.document_schema_version as u16,
            registry_version: row.registry_version as u16,
            defaults_digest: row.defaults_digest,
        },
        environment: binding.environment,
        actor: row.actor,
        committed_at: row.committed_at,
        reason: row.reason_code,
        issue_number: row.issue_number,
        changes: row.changes,
        request_digest: row.request_digest,
    })
}

fn environment_marker(environment: Environment) -> Result<String, SwitchFailure> {
    let marker = match environment {
        Environment::Development => "development",
        Environment::Staging => "staging",
        Environment::Production => "production",
        Environment::Unknown => return Err(SwitchFailure::Malformed),
    };
    Ok(marker.to_owned())
}

pub(super) fn policy_document(policy: &StoredPolicy) -> Result<Document, SwitchFailure> {
    let binding = policy.snapshot.binding();
    if binding.scope != Scope::AgentManager
        || policy.updated_at.timestamp_millis() < 0
        || policy.last_change_id.is_nil()
    {
        return Err(SwitchFailure::Malformed);
    }
    let version = policy.snapshot.version();
    let row = PolicyRow {
        id: SINGLETON.to_owned(),
        epoch: version.epoch.to_string(),
        revision: version.revision.get(),
        document_schema_version: i32::from(version.document_schema_version),
        registry_version: i32::from(version.registry_version),
        environment: environment_marker(binding.environment)?,
        profile: PROFILE.to_owned(),
        defaults_digest: version.defaults_digest.clone(),
        legacy_overrides: policy.legacy_overrides.clone(),
        decisions: policy
            .snapshot
            .decisions()
            .iter()
            .map(|(key, decision)| DecisionEntry { key, decision })
            .collect(),
        updated_at: policy.updated_at,
        last_change_id: policy.last_change_id.to_string(),
    };
    bson::serialize_to_document(&row).map_err(|_| SwitchFailure::Malformed)
}

pub(super) fn receipt_document(record: &StoredReceipt) -> Result<Document, SwitchFailure> {
    let row = ReceiptRow {
        id: operation_key(record.id),
        epoch: record.version.epoch.to_string(),
        revision: record.version.revision.get(),
        document_schema_version: i32::from(record.version.document_schema_version),
        registry_version: i32::from(record.version.registry_version),
        environment: environment_marker(record.environment)?,
        profile: PROFILE.to_owned(),
        defaults_digest: record.version.defaults_digest.clone(),
        operation_id: record.id.operation_id.to_string(),
        actor: record.actor.clone(),
        committed_at: record.committed_at,
        reason_code: record.reason,
        issue_number: record.issue_number,
        changes: record.changes.clone(),
        request_digest: record.request_digest.clone(),
    };
    let document = bson::serialize_to_document(&row).map_err(|_| SwitchFailure::Malformed)?;
    receipt(document.clone())?;
    Ok(document)
}

#[cfg(test)]
mod tests;
