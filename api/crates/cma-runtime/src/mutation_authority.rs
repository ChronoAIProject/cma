#[cfg(test)]
use std::collections::BTreeMap;
use std::path::Path;

use cma_runtime::authority_admission::{
    advance_history, authority_epoch, authority_format, authority_kind, authority_order,
    authority_retired, authority_stale, authority_stamp, compare_latest_identity, removed_home,
    retains_incarnation, retires_before, same_coordinate, skill_successor,
};
use cma_runtime::indexed_authority::{self as indexed, resource_matches, Resource};
use cma_runtime_wire::agent_process_identity::AgentProcessAction;
use serde::{Deserialize, Serialize};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_journal::{self, Operation, Subject};

#[cfg(test)]
#[path = "mutation_authority_fold.rs"]
mod fold;
#[path = "mutation_authority_io.rs"]
mod io;

const AUTHORITY_VERSION: u32 = 1;
pub(super) const MAX_AUTHORITY_BYTES: u64 = 64 * 1024;
pub(super) const MAX_AUTHORITY_RECORDS: usize = 4_096;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ResourceKey {
    Worktree {
        workspace: String,
        name: String,
    },
    AgentHome {
        agent_id: String,
    },
    AgentSkill {
        agent_id: String,
        skill_id: String,
    },
    AgentProcess {
        agent_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        incarnation: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Disposition {
    Present,
    Absent,
}

impl Disposition {
    // formal: no decision — Carry the retained kind to its corresponding proof tag.
    pub(super) fn observed(self) -> indexed::Disposition {
        match self {
            Self::Present => indexed::Disposition::Present,
            Self::Absent => indexed::Disposition::Absent,
        }
    }
}

impl ResourceKey {
    // formal: no decision — Borrow every field of the stored resource key.
    pub(super) fn observed(&self) -> Resource<'_> {
        match self {
            Self::Worktree { workspace, name } => Resource::Worktree(workspace, name),
            Self::AgentHome { agent_id } => Resource::Home(agent_id),
            Self::AgentSkill { agent_id, skill_id } => Resource::Skill(agent_id, skill_id),
            Self::AgentProcess { agent_id, incarnation } => Resource::Process(agent_id, *incarnation),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    version: u32,
    sandbox_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime_generation: Option<u64>,
    pub(super) authority_fence: u64,
    pub(super) resource: ResourceKey,
    pub(super) disposition: Disposition,
    operation_id: String,
    request_sha256: String,
    payload_sha256: String,
    subject: Subject,
}

impl Record {
    // formal: no decision — Borrow the immutable version, sandbox and generation from the decoded record.
    pub(super) fn stamp(&self) -> (u32, &str, Option<u64>) {
        (self.version, &self.sandbox_id, self.runtime_generation)
    }

    pub(crate) fn inventory_name(&self, config: &RuntimeConfig) -> std::path::PathBuf {
        io::record_path(&crate::mutation_scope::root(config, &self.subject), self)
    }

    /// Validate a preserved V1 payload without invoking the mutating scanner.
    // formal: core — Reject an oversized authority record before decoding and validating it. | authority_admission::authority_format
    pub(crate) fn decode_inventory(
        bytes: &[u8],
        config: &RuntimeConfig,
        path: &Path,
    ) -> Result<Self> {
        if !authority_format(bytes.len() as u64) {
            return Err(corrupt("mutation authority record is oversized"));
        }
        let record = serde_json::from_slice(bytes)
            .map_err(|_| corrupt("mutation authority record is invalid"))?;
        validate_record(&record, config, path)?;
        Ok(record)
    }

    pub(super) fn new(config: &RuntimeConfig, authority_fence: u64, operation: &Operation) -> Self {
        let (resource, disposition) = resource_operation(operation);
        Self {
            version: AUTHORITY_VERSION,
            sandbox_id: config.sandbox_id.clone(),
            runtime_generation: crate::mutation_scope::generation(config, &operation.subject),
            authority_fence,
            resource,
            disposition,
            operation_id: operation.operation_id.clone(),
            request_sha256: operation.request_sha256.clone(),
            payload_sha256: operation.payload_sha256.clone(),
            subject: operation.subject.clone(),
        }
    }

    pub(crate) fn operation(&self) -> Operation {
        Operation {
            operation_id: self.operation_id.clone(),
            request_sha256: self.request_sha256.clone(),
            payload_sha256: self.payload_sha256.clone(),
            subject: self.subject.clone(),
        }
    }
}

/// Durably admit mutation authority before recovery, preflight, or resource effects.
#[cfg(test)]
pub(crate) fn admit(
    config: &RuntimeConfig,
    authority_fence: u64,
    operation: &Operation,
) -> Result<()> {
    admit_many(config, authority_fence, std::slice::from_ref(operation))
}

/// Reserve the entire preparation pair before admitting either original intent.
#[cfg(test)]
pub(crate) fn admit_many(
    config: &RuntimeConfig,
    authority_fence: u64,
    operations: &[Operation],
) -> Result<()> {
    for operation in operations {
        mutation_journal::validate_operation(config, operation)?;
    }
    if authority_fence == 0 {
        return Err(RuntimeError::rejected(
            "mutation_authority_invalid",
            "runtime mutation authority fence must be nonzero",
        ));
    }
    admit_once(config, authority_fence, operations, true)
}

#[cfg(test)]
fn admit_once(
    config: &RuntimeConfig,
    authority_fence: u64,
    operations: &[Operation],
    retry_race: bool,
) -> Result<()> {
    let files = files(config)?;
    let records = files
        .iter()
        .map(|file| file.record.clone())
        .collect::<Vec<_>>();
    let mut proposed = records.clone();
    let mut additions = Vec::new();
    for operation in operations {
        require_skill_parent(&proposed, operation)?;
        let incoming = Record::new(config, authority_fence, operation);
        let relevant = proposed
            .iter()
            .filter(|record| record.resource == incoming.resource)
            .collect::<Vec<_>>();
        if authorize(&relevant, &incoming)? {
            proposed.push(incoming.clone());
            additions.push(incoming);
        }
    }
    crate::mutation_capacity::check_loaded(config, &records, operations)?;
    let mut files = fold::prune(files)?;
    for incoming in additions {
        // The derived folded population plus one append is reserved above.
        if files.len() + 1 >= MAX_AUTHORITY_RECORDS {
            return Err(crate::mutation_capacity::exhausted());
        }
        let root = crate::mutation_scope::root(config, &incoming.subject);
        match io::persist_new(&root, &incoming) {
            Ok(()) => {}
            Err(error) if retry_race && error.code == "mutation_authority_raced" => {
                return admit_once(config, authority_fence, operations, false);
            }
            Err(error) => return Err(error),
        }
        files.push(io::AuthorityFile {
            path: io::record_path(&root, &incoming),
            record: incoming,
        });
        files = fold::prune(files)?;
    }
    Ok(())
}

/// Return the current acknowledgement fence when a started operation still owns authority.
#[cfg(test)]
pub(crate) fn recovery_fence(config: &RuntimeConfig, operation: &Operation) -> Result<Option<u64>> {
    mutation_journal::validate_operation(config, operation)?;
    let (resource, _) = resource_operation(operation);
    let records = records(config)?;
    if require_skill_parent(&records, operation).is_err() {
        return Ok(None);
    }
    Ok(
        current(records.iter().filter(|record| record.resource == resource))
            .filter(|record| record.operation() == *operation)
            .map(|record| record.authority_fence),
    )
}

pub(super) fn authorize(current_records: &[&Record], incoming: &Record) -> Result<bool> {
    let Some(latest) = current(current_records.iter().copied()) else {
        return Ok(true);
    };
    if authority_retired(latest.disposition.observed(), incoming.disposition.observed()) {
        return Err(RuntimeError::rejected(
            "mutation_authority_retired",
            "resource cleanup permanently dominates later create authority",
        ));
    }
    if authority_stale(incoming.authority_fence, latest.authority_fence) {
        return Err(RuntimeError::rejected(
            "mutation_authority_stale",
            "runtime mutation authority fence is stale",
        ));
    }
    if skill_successor(
        skill_sequence(&latest.subject),
        skill_sequence(&incoming.subject),
        latest.authority_fence,
        incoming.authority_fence,
    ) {
        return Ok(true);
    }
    let same_disposition = current_records
        .iter()
        .filter(|record| authority_kind(record.disposition.observed(), incoming.disposition.observed()))
        .collect::<Vec<_>>();
    if let Some(identity) = same_disposition.first() {
        if identity.operation() != incoming.operation() {
            return Err(RuntimeError::rejected(
                "mutation_authority_conflict",
                "resource authority changed operation identity",
            ));
        }
    }
    if compare_latest_identity(latest.disposition.observed(), incoming.disposition.observed())
        && latest.operation() != incoming.operation()
    {
        return Err(RuntimeError::rejected(
            "mutation_authority_conflict",
            "resource create authority changed operation identity",
        ));
    }
    Ok(!current_records.iter().any(|record| {
        same_coordinate(
            (record.authority_fence, record.disposition.observed()),
            (incoming.authority_fence, incoming.disposition.observed()),
        ) && record.operation() == incoming.operation()
    }))
}

pub(super) fn current<'a>(records: impl Iterator<Item = &'a Record>) -> Option<&'a Record> {
    records.max_by_key(|record| authority_order(record.authority_fence, record.disposition.observed()))
}

#[cfg(test)]
pub(crate) fn records(config: &RuntimeConfig) -> Result<Vec<Record>> {
    files(config).map(|files| files.into_iter().map(|file| file.record).collect())
}

#[cfg(test)]
fn files(config: &RuntimeConfig) -> Result<Vec<io::AuthorityFile>> {
    let mut files = Vec::new();
    let mut budget = crate::mutation_recovery::ScanBudget::new(MAX_AUTHORITY_RECORDS);
    for root in crate::mutation_scope::roots(config)? {
        files.extend(io::scan(&root, &mut budget)?);
    }
    let mut grouped = BTreeMap::<ResourceKey, Vec<&Record>>::new();
    for file in &files {
        validate_record(&file.record, config, &file.path)?;
        grouped
            .entry(file.record.resource.clone())
            .or_default()
            .push(&file.record);
    }
    for history in grouped.values() {
        validate_history(history)?;
    }
    Ok(files)
}

fn validate_record(record: &Record, config: &RuntimeConfig, path: &Path) -> Result<()> {
    let operation = record.operation();
    let (resource, disposition) = resource_operation(&operation);
    if !authority_stamp(
        record.stamp(),
        &config.sandbox_id,
        crate::mutation_scope::generation(config, &record.subject),
    ) || !authority_epoch(record.authority_fence)
        || !resource_matches(record.resource.observed(), resource.observed())
        || !authority_kind(record.disposition.observed(), disposition.observed())
        || mutation_journal::validate_operation(config, &operation).is_err()
        || path != record.inventory_name(config)
    {
        return Err(corrupt("runtime mutation authority record is invalid"));
    }
    Ok(())
}

pub(super) fn validate_history(records: &[&Record]) -> Result<()> {
    let present = records
        .iter()
        .filter(|record| record.disposition == Disposition::Present)
        .collect::<Vec<_>>();
    let absent = records
        .iter()
        .filter(|record| record.disposition == Disposition::Absent)
        .collect::<Vec<_>>();
    if !(same_identity(&present) || progressive_skills(&present)) || !same_identity(&absent) {
        return Err(corrupt(
            "runtime mutation authority has conflicting operation identities",
        ));
    }
    if let Some(first_absent) = absent.iter().map(|record| record.authority_fence).min() {
        if present
            .iter()
            .any(|record| !retires_before(first_absent, record.authority_fence))
        {
            return Err(corrupt(
                "runtime mutation authority recreates a retired resource",
            ));
        }
    }
    Ok(())
}

fn skill_sequence(subject: &Subject) -> Option<u64> {
    match subject {
        Subject::InstallAgentSkill { request } => Some(request.sequence()),
        _ => None,
    }
}
fn progressive_skills(records: &[&&Record]) -> bool {
    let mut ordered = records.to_vec();
    ordered.sort_by_key(|r| r.authority_fence);
    ordered.iter().all(|r| skill_sequence(&r.subject).is_some())
        && ordered.windows(2).all(|pair| {
            let a = pair[0];
            let b = pair[1];
            a.operation() == b.operation()
                || advance_history(
                    skill_sequence(&a.subject),
                    skill_sequence(&b.subject),
                    a.authority_fence,
                    b.authority_fence,
                )
        })
}

fn same_identity(records: &[&&Record]) -> bool {
    records.first().is_none_or(|first| {
        records
            .iter()
            .all(|record| record.operation() == first.operation())
    })
}

pub(crate) fn resource_operation(operation: &Operation) -> (ResourceKey, Disposition) {
    match &operation.subject {
        Subject::AddWorktree {
            workspace, name, ..
        } => (
            ResourceKey::Worktree {
                workspace: workspace.clone(),
                name: name.clone(),
            },
            Disposition::Present,
        ),
        Subject::RemoveWorktree { workspace, name } => (
            ResourceKey::Worktree {
                workspace: workspace.clone(),
                name: name.clone(),
            },
            Disposition::Absent,
        ),
        Subject::InstallAgentSkill { request } => (
            ResourceKey::AgentSkill {
                agent_id: request.agent_id.as_str().into(),
                skill_id: request.skill.id.clone(),
            },
            Disposition::Present,
        ),
        Subject::CreateAgentHome { agent_id } => (
            ResourceKey::AgentHome {
                agent_id: agent_id.clone(),
            },
            Disposition::Present,
        ),
        Subject::RemoveAgentHome { agent_id } => (
            ResourceKey::AgentHome {
                agent_id: agent_id.clone(),
            },
            Disposition::Absent,
        ),
        Subject::OpenAgent { agent_id, .. } => (
            process_resource(agent_id, operation, AgentProcessAction::Open),
            Disposition::Present,
        ),
        Subject::CloseAgent { agent_id } => (
            process_resource(agent_id, operation, AgentProcessAction::Close),
            Disposition::Absent,
        ),
    }
}

// formal: core — Use the observed wire incarnation and preserve the legacy implicit first incarnation. | authority_admission::retains_incarnation
fn process_resource(
    agent_id: &str,
    operation: &Operation,
    action: AgentProcessAction,
) -> ResourceKey {
    ResourceKey::AgentProcess {
        agent_id: agent_id.into(),
        incarnation: retains_incarnation(action.incarnation(agent_id, &operation.operation_id)),
    }
}

pub(super) fn corrupt(detail: &str) -> RuntimeError {
    RuntimeError::rejected("mutation_authority_corrupt", detail)
}

#[cfg(test)]
pub(super) fn io_error(operation: &'static str, error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "mutation_authority_unavailable",
        format!("{operation}: {error}"),
    )
}

#[cfg(test)]
#[path = "mutation_authority_tests.rs"]
mod tests;

// formal: core — Search only the exact retained Home owner for a dominating retirement. | authority_admission::removed_home
pub(super) fn require_skill_parent(records: &[Record], operation: &Operation) -> Result<()> {
    let Subject::InstallAgentSkill { request } = &operation.subject else {
        return Ok(());
    };
    if records.iter().any(|record| {
        removed_home(record.resource.observed(), request.agent_id.as_str(), record.disposition.observed())
    }) {
        return Err(RuntimeError::rejected("mutation_authority_retired", "agent home cleanup dominates skill installation"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "mutation_authority_capacity_tests.rs"]
mod capacity_tests;
