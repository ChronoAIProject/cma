use std::path::Path;

use cma_runtime::indexed_authority::{
    self as indexed, Endpoint, PendingRead, Resource, Scope, TargetRead,
};
use rusqlite::{params, Connection, OptionalExtension};

use super::{fence, invalid, storage_error};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::mutation_authority::{self as v1, Disposition, Record, ResourceKey};
use crate::mutation_journal::{Operation, Subject};

// formal: no decision — Borrow each lookup scope tag and the slot key carried by its wire variant.
fn scope_view(scope: &super::MutationScope) -> Scope<'_> {
    use super::MutationScope;
    match scope {
        MutationScope::Sandbox => Scope::Sandbox,
        MutationScope::Credential => Scope::Credential,
        MutationScope::Workspace { .. } => Scope::Workspace,
        MutationScope::AgentSlot { slot, .. } => Scope::Slot(slot),
    }
}

// formal: no decision — Project the resource's tagged SQLite key.
fn resource_view(resource: &ResourceKey) -> Resource<'_> {
    match resource {
        ResourceKey::Worktree { workspace, name } => Resource::Worktree(workspace, name),
        ResourceKey::AgentHome { agent_id } => Resource::Home(agent_id),
        ResourceKey::AgentSkill { agent_id, skill_id } => Resource::Skill(agent_id, skill_id),
        ResourceKey::AgentProcess {
            agent_id,
            incarnation,
        } => Resource::Process(agent_id, *incarnation),
    }
}

// formal: no decision — Carry the stored wire tag to the checked indexed selection.
fn disposition_view(disposition: Disposition) -> indexed::Disposition {
    match disposition {
        Disposition::Present => indexed::Disposition::Present,
        Disposition::Absent => indexed::Disposition::Absent,
    }
}

// formal: core — Keep SQLite writes and Serde encoding around checked endpoint selection. | indexed_authority::endpoint_replaced
pub(super) fn admit(
    db: &Connection,
    config: &RuntimeConfig,
    fence: u64,
    operation: &Operation,
) -> Result<()> {
    let (resource, _) = v1::resource_operation(operation);
    if let Subject::InstallAgentSkill { request } = &operation.subject {
        let parent = ResourceKey::AgentHome {
            agent_id: request.agent_id.as_str().into(),
        };
        v1::require_skill_parent(&load(db, config, &parent, &[0; 8])?, operation)?;
    }
    let scope = crate::mutation_scope::generation(config, &operation.subject)
        .unwrap_or(0)
        .to_be_bytes();
    let mut records = load(db, config, &resource, &scope)?;
    let incoming = Record::new(config, fence, operation);
    if !v1::authorize(&records.iter().collect::<Vec<_>>(), &incoming)? {
        return Ok(());
    }
    if indexed::creates_authority(records.len()) {
        db.execute(
            "UPDATE accounting SET authority=authority+1 WHERE singleton=1",
            [],
        )
        .map_err(|_| storage_error())?;
    }
    records.push(incoming);
    let mut present = None;
    let mut first_absent = None;
    let mut last_absent = None;
    for record in &records {
        let disposition = disposition_view(record.disposition);
        for (endpoint, selection) in [
            (Endpoint::LatestPresent, &mut present),
            (Endpoint::FirstAbsent, &mut first_absent),
            (Endpoint::LastAbsent, &mut last_absent),
        ] {
            if indexed::endpoint_replaced(
                endpoint,
                disposition,
                selection.map(|previous: &Record| previous.authority_fence),
                record.authority_fence,
            ) {
                *selection = Some(record);
            }
        }
    }
    let encode = |record: Option<&Record>| -> Result<Option<Vec<u8>>> {
        record
            .map(|record| {
                let bytes = serde_json::to_vec(record).map_err(|_| invalid())?;
                if !indexed::authority_bytes(bytes.len(), v1::MAX_AUTHORITY_BYTES as usize) {
                    return Err(invalid());
                }
                Ok(bytes)
            })
            .transpose()
    };
    db.execute("INSERT INTO authority VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(scope,resource) DO UPDATE SET high_water=excluded.high_water, present=excluded.present, first_absent=excluded.first_absent, last_absent=excluded.last_absent",
        params![scope.as_slice(), key(&resource)?, fence::encode(fence).as_slice(), encode(present)?, encode(first_absent)?, encode(last_absent)?])
        .map_err(|_| storage_error())?;
    Ok(())
}

pub(super) fn key(resource: &ResourceKey) -> Result<String> {
    serde_json::to_string(resource).map_err(|_| invalid())
}

pub(super) fn load(
    db: &Connection,
    config: &RuntimeConfig,
    resource: &ResourceKey,
    scope: &[u8; 8],
) -> Result<Vec<Record>> {
    type Stored = (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>);
    let row: Option<Stored> = db.query_row(
        "SELECT high_water,present,first_absent,last_absent FROM authority WHERE scope=? AND resource=?",
        params![scope.as_slice(), key(resource)?],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).optional().map_err(|_| storage_error())?;
    let Some((high, present, first, last)) = row else {
        return Ok(Vec::new());
    };
    decode(
        config,
        resource,
        scope,
        &high,
        [present.as_deref(), first.as_deref(), last.as_deref()],
    )
}

// formal: core — Decode wire records, then check the typed resource key, scope, column and high water. | indexed_authority::row_lineage
pub(super) fn decode(
    config: &RuntimeConfig,
    resource: &ResourceKey,
    scope: &[u8; 8],
    high: &[u8],
    blobs: [Option<&[u8]>; 3],
) -> Result<Vec<Record>> {
    let mut records = Vec::new();
    let mut absent_fences = [None, None];
    for (column, bytes) in blobs.into_iter().enumerate() {
        if let Some(bytes) = bytes {
            if !indexed::authority_bytes(bytes.len(), v1::MAX_AUTHORITY_BYTES as usize) {
                return Err(invalid());
            }
            let record: Record = serde_json::from_slice(bytes).map_err(|_| invalid())?;
            let operation = record.operation();
            crate::mutation_journal::validate_operation(config, &operation)
                .map_err(|_| invalid())?;
            let (expected, absence_slot) = indexed::authority_column(column);
            if record != Record::new(config, record.authority_fence, &operation)
                || !indexed::resource_matches(
                    resource_view(&record.resource),
                    resource_view(resource),
                )
                || !indexed::row_lineage(
                    record.authority_fence,
                    disposition_view(record.disposition),
                    expected,
                    crate::mutation_scope::generation(config, &operation.subject).unwrap_or(0),
                    u64::from_be_bytes(*scope),
                )
            {
                return Err(invalid());
            }
            if let Some(at) = absence_slot {
                absent_fences[at] = Some(record.authority_fence);
            }
            records.push(record);
        }
    }
    if !indexed::absence_bounds(absent_fences[0], absent_fences[1]) {
        return Err(invalid());
    }
    v1::validate_history(&records.iter().collect::<Vec<_>>()).map_err(|_| invalid())?;
    let fences: Vec<_> = records.iter().map(|r| r.authority_fence).collect();
    if !indexed::high_water(&fences, fence::decode(high)?) {
        return Err(invalid());
    }
    Ok(records)
}

pub(super) struct Historical<'a> {
    pub(super) fence: u64,
    held: bool,
    workspace: Option<&'a str>,
    slot: Option<&'a str>,
    worktree: Option<&'a str>,
}

impl Historical<'_> {
    // formal: core — Execute the chosen SQLite read and keep the historical-hold error. | indexed_authority::pending_read
    pub(super) fn require_reconciled(
        &self,
        db: &Connection,
        home: &Path,
        mutation: &super::Mutation,
    ) -> Result<()> {
        let unresolved =
            match indexed::pending_read(scope_view(&mutation.scope), mutation.descendants) {
                PendingRead::Global => db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM operations WHERE status IN (0,1,4))",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|_| storage_error())?,
                PendingRead::Target => self.has_pending_target(db, home, mutation)?,
                PendingRead::Skip => false,
            };
        if unresolved {
            return Err(crate::failure::RuntimeError::rejected(
                "runtime_mutation_historical_hold",
                "historical authority or unfinished effects require reconciliation",
            ));
        }
        Ok(())
    }

    // formal: core — Read the exact pending target and scan descendants only when directed. | indexed_authority::target_read
    fn has_pending_target(
        &self,
        db: &Connection,
        home: &Path,
        mutation: &super::Mutation,
    ) -> Result<bool> {
        let (slot, workspace, worktree) = (self.slot, self.workspace, self.worktree);
        let pending = db
            .query_row(
                "SELECT EXISTS(
                 SELECT 1 FROM operations WHERE status IN (0,1,4) AND (
                     coalesce(json_extract(CAST(identity AS TEXT),'$.subject.agent_id'),
                              json_extract(CAST(identity AS TEXT),'$.subject.request.agent_id'))=?1
                     OR (json_extract(CAST(identity AS TEXT),'$.subject.workspace') IS NOT NULL
                         AND (?2 IS NULL OR json_extract(CAST(identity AS TEXT),'$.subject.workspace')=?2)
                         AND (?3 IS NULL OR json_extract(CAST(identity AS TEXT),'$.subject.name')=?3))
                 )
             )",
                params![slot, workspace, worktree],
                |row| row.get(0),
            )
            .map_err(|_| storage_error())?;
        match indexed::target_read(
            self.held,
            pending,
            scope_view(&mutation.scope),
            mutation.descendants,
        ) {
            TargetRead::Hold => Ok(true),
            TargetRead::Descendants => pending_workspace_descendant(db, home, workspace),
            TargetRead::Clear => Ok(false),
        }
    }
}

/// The old workspace key is a physical name. Agent keys use the durable slot ID.
/// A missing name cannot exclude a legacy workspace effect from the target.
// formal: core — Validate physical components and derive historical authority under the held transaction. | indexed_authority::historical_worktree
pub(super) fn historical<'a>(
    db: &Connection,
    mutation: &'a super::Mutation,
) -> Result<Historical<'a>> {
    let workspace = mutation.historical_workspace.as_deref();
    if let Some(name) = workspace {
        crate::paths::safe_component(name, "historical workspace")?;
    }
    let scope = scope_view(&mutation.scope);
    if !indexed::scope_uses_index(scope) {
        return Ok(Historical {
            fence: 0,
            held: false,
            workspace: None,
            slot: None,
            worktree: None,
        });
    }
    let slot = indexed::slot_identity(scope);
    let worktree = mutation.historical_worktree.as_deref();
    if !indexed::historical_worktree(worktree, slot, workspace) {
        return Err(invalid());
    }
    if let Some(name) = worktree {
        crate::paths::safe_component(name, "historical worktree")?;
    }
    let (high, held): (Option<Vec<u8>>, bool) = db
        .query_row(
            "WITH candidates AS (
                 SELECT high_water,last_absent,
                        json_extract(resource,'$.kind') AS kind,
                        json_extract(resource,'$.agent_id')=?1 AS is_slot,
                        json_extract(resource,'$.workspace')=?2
                            AND json_extract(resource,'$.name')=?3 AS exact_worktree
                 FROM authority
                 WHERE json_extract(resource,'$.agent_id')=?1
                    OR (json_extract(resource,'$.kind')='worktree'
                        AND (?2 IS NULL OR json_extract(resource,'$.workspace')=?2)
                        AND (?3 IS NULL OR json_extract(resource,'$.name')=?3))
             )
             SELECT max(CASE WHEN is_slot OR (kind='worktree' AND exact_worktree) THEN high_water END),
                 coalesce(max(CASE WHEN kind='agent_home' AND last_absent IS NOT NULL THEN 1
                    WHEN kind='worktree' AND (?2 IS NULL OR
                        (?1 IS NOT NULL AND (?3 IS NULL OR last_absent IS NOT NULL))) THEN 1
                    ELSE 0 END),0)
             FROM candidates",
            params![slot, workspace, worktree],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| storage_error())?;

    Ok(Historical {
        fence: indexed::historical_fence(high.as_deref()).ok_or_else(invalid)?,
        held,
        slot,
        workspace,
        worktree,
    })
}

// formal: core — Parse the observed legacy workspace and compare it with the requested workspace. | indexed_authority::pending_member
fn pending_workspace_descendant(
    db: &Connection,
    home: &Path,
    workspace: Option<&str>,
) -> Result<bool> {
    let mut statement = db
        .prepare("SELECT identity FROM operations WHERE status IN (0,1,4)")
        .map_err(|_| storage_error())?;
    let mut rows = statement.query([]).map_err(|_| storage_error())?;
    while let Some(row) = rows.next().map_err(|_| storage_error())? {
        let bytes: Vec<u8> = row.get(0).map_err(|_| invalid())?;
        let operation: Operation = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let member = match operation.subject {
            Subject::AddWorktree { workspace, .. } | Subject::RemoveWorktree { workspace, .. } => {
                Some(workspace)
            }
            Subject::OpenAgent { cwd, .. } => {
                crate::worktree::parse_path(home, Path::new(&cwd)).map(|(workspace, _)| workspace)
            }
            _ => None,
        };
        // Some old slot operations carry no workspace proof. Destruction
        // requires positive evidence that each unsettled child is elsewhere.
        if indexed::pending_member(member.as_deref(), workspace) {
            return Ok(true);
        }
    }
    Ok(false)
}
