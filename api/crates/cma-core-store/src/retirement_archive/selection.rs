//! Typed ownership closure, never a generic identity/prefix scan.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, Sandbox};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use super::catalog_rules::{
    archive_policy_checks, archive_policy_rows, archive_sandbox_collection, OwnedRows, Policy,
    PolicyRows,
};
use super::lineage::{Lineage, ProvenanceReader};
use super::lineage_rules::{archive_lineage_creation_binds, archive_lineage_fits};
pub use super::selection_rules::ResourceKind;
use super::selection_rules::{
    archive_agent_log_open, archive_resource_accepted, archive_resource_collection,
    archive_rows_absent,
};
use super::{activity, budget, Request, Result, REFUSED};
use crate::{
    agent_log_segments::read_observation::ReadPort,
    agent_log_storage::{
        scan::scan_collection,
        scan_telemetry::{Counters, ScanCaller},
        QUARANTINE_FIELD,
    },
    core_store::SANDBOXES,
    workspaces::read_workspace,
    worktrees::read_worktree,
};

/// The longest check of one whole collection.
const ROW_LIMIT: Duration = Duration::from_secs(30);

/// Every identity whose rows belong to one archive.
pub struct Closure {
    pub sandbox: Vec<String>,
    pub owner: String,
    pub agents: Vec<String>,
    pub resources: Vec<String>,
    pub commands: Vec<String>,
}

/// The parents that a live resource names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResource {
    pub sandbox: String,
    pub workspace: Option<String>,
    pub worktree: Option<String>,
    pub agent: Option<String>,
}

/// What the application reads for an archive.
pub trait ArchivePort: Sync {
    type Reads: ReadPort;

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox>;
    /// Require the row of an admitted archive for exactly this request.
    fn require_accepted(&self, row: &Document, request: &Request, bytes: &[u8]) -> Result<()>;
    /// The totals that the application reports for its complete scans.
    fn scan_counters(&self) -> Arc<Counters>;
}

/// Tell whether a row is a deletion record, or refuse a damaged one.
pub type DeletionCheck = fn(&Document) -> Result<bool>;

/// The application's checks of rows that are not plain records.
#[derive(Clone)]
pub struct ShapeChecks {
    /// The filter for a Sandbox row of an unknown work version.
    pub unknown_sandbox: Document,
    /// Tell whether a document row is a known deletion record.
    pub known_deletion: DeletionCheck,
}

/// Require the creation entry of an Agent to name its own resources.
// formal: core — Accept a creation entry only as the first one and with the Workspace and the Worktree of the Agent. | retirement_archive::lineage_rules::archive_lineage_creation_binds
pub fn require_own_creation(
    entry: &AgentLogEntry,
    agent: &Agent,
) -> std::result::Result<(), SandboxStoreError> {
    let AgentLogKind::Created {
        workspace_id,
        worktree_id,
    } = &entry.kind
    else {
        return Ok(());
    };
    if archive_lineage_creation_binds(
        entry.seq,
        workspace_id == &agent.workspace_id,
        worktree_id == agent.creation_worktree_id(),
    ) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// Refuse an archive while the Sandbox has an open debt.
// formal: core — Refuse the archive while one open or unclear debt is found within five seconds. | retirement_archive::selection_rules::archive_rows_absent
pub async fn require_settled_debt(
    db: &Database,
    collection: &str,
    sandbox: &str,
    session: &mut ClientSession,
) -> Result<()> {
    let limit = Duration::from_secs(5);
    refuse_any(db, collection, blocking_debt(sandbox), limit, session).await
}

// formal: blocked — Ask for a debt of this Sandbox that is not settled and for every debt without a clear Sandbox. | MongoDB filter | The server checks the stored types and values; the test fixes the exact filter. | retirement_archive_selection::the_debt_filter_finds_open_and_unclear_debts
pub fn blocking_debt(sandbox: &str) -> Document {
    // Aggregation expressions check the BSON value itself. Query equality
    // and query type checks can accept one element of a malformed array.
    doc! {"$expr": {"$or": [
        {"$ne": [{"$type": "$sandbox_id"}, "string"]},
        {"$eq": ["$sandbox_id", ""]},
        {"$and": [
            {"$eq": ["$sandbox_id", {"$literal": sandbox}]},
            {"$or": [
                {"$ne": [{"$type": "$status"}, "string"]},
                {"$ne": ["$status", "settled"]},
            ]},
        ]},
    ]}}
}

/// Select the rows of one collection for the archive.
// formal: core — Check the shapes and versions that the policy requires before selecting its rows. | retirement_archive::catalog_rules::archive_policy_checks
pub async fn selection(
    db: &Database,
    name: &str,
    policy: Policy,
    closure: &Closure,
    shapes: &ShapeChecks,
    session: &mut ClientSession,
) -> Result<Document> {
    let checks = archive_policy_checks(policy);
    if checks.budget_shapes {
        budget::require_known_shapes(db, session).await?;
    }
    // Check the whole namespace so an unknown ownership shape cannot evade selection.
    if checks.document_shapes {
        require_known_document_shapes(db, name, shapes.known_deletion, session).await?;
    }
    if checks.known_version {
        refuse_any(db, name, unknown_version(name, shapes), ROW_LIMIT, session).await?;
    }
    if checks.empty {
        // The removed/encrypted/indirect schema has no qualified closure.
        // Check the whole namespace in the same snapshot; even unrelated
        // rows refuse, because disjoint ownership cannot currently be proved.
        refuse_any(db, name, doc! {}, ROW_LIMIT, session).await?;
    }
    match archive_policy_rows(policy) {
        PolicyRows::Owned(rows) => Ok(owned_rows(rows, closure)),
        PolicyRows::Activity => {
            activity::selection(db, &closure.resources, &closure.sandbox, session).await
        }
        PolicyRows::Nothing => Ok(no_rows()),
    }
}

/// Ask for the rows with an unknown version.
// formal: core — Use the work versions for Sandbox rows and version one for every other row. | retirement_archive::catalog_rules::archive_sandbox_collection
pub fn unknown_version(name: &str, shapes: &ShapeChecks) -> Document {
    if archive_sandbox_collection(name) {
        shapes.unknown_sandbox.clone()
    } else {
        other_version()
    }
}

/// Ask for the rows whose stored version is not version one.
// formal: blocked — Compare the stored version itself with version one. | MongoDB aggregation expression | The server compares the whole value; a missing version, another type and a list with version one in it are other versions. | retirement_archive_selection::a_version_is_compared_as_one_value
pub fn other_version() -> Document {
    doc! {"$expr":{"$ne":["$document_schema_version", 1_i64]}}
}

/// Ask for no row at all.
// formal: no decision — Every stored row has an identity, so this filter matches none.
pub fn no_rows() -> Document {
    doc! {"_id":{"$exists":false}}
}

/// Ask for the rows that a policy gives to this closure.
// formal: blocked — Write the owned rows of each policy as a filter. | MongoDB filter | The server compares the stored owners; catalog_rules::archive_policy_rows selects the kind of rows, and the test fixes the exact filter of every policy. | retirement_archive_selection::every_policy_asks_only_for_rows_of_the_closure
pub fn owned_rows(rows: OwnedRows, closure: &Closure) -> Document {
    match rows {
        OwnedRows::Sandbox(paths) => fields(paths, &closure.sandbox),
        OwnedRows::Agent(paths) => fields(paths, &closure.agents),
        OwnedRows::Command => doc! {"$or":[
            fields(&["command_id"], &closure.commands),
            fields(&["record.agent_id"], &closure.agents),
            fields(&["record.resources.sandbox_id"], &closure.sandbox)
        ]},
        // Public document creation accepts an origin annotation. It is not
        // authority to archive another account's body under a guessed Agent ID.
        OwnedRows::Documents => doc! {"$or":[
            {"$and":[
                {"document_schema_version":1_i64,"owner_subject":&closure.owner,"record.metadata.owner_subject":&closure.owner},
                fields(&["record.metadata.origin_agent_id", "record.runtime_author_agent_id"], &closure.agents)
            ]},
            {"$and":[
                {"document_schema_version":2_i64,"audit_owner_subject":&closure.owner,"audit.metadata.owner_subject":&closure.owner},
                fields(&["audit.metadata.origin_agent_id", "audit.runtime_author_agent_id"], &closure.agents)
            ]}
        ]},
        OwnedRows::Budget => doc! {"$or":[
            // Full shapes were checked above. Only reservation families carry
            // record-level ownership; independent accounting stays excluded.
            {"$and":[
                {"_id":{"$regex":r"\A(?:command|turn|request):"}},
                fields(&["record.agent_id", "record.hold.scope.agent_id"], &closure.agents)
            ]},
            // Request-turn ledgers and stop evidence have no record-level owner.
            // Known shapes prove <family>:<Agent ID>:<decimal turn>; generated
            // Agent IDs (agt_ + UUID simple) contain no colon. Compare complete
            // segments so neighbouring IDs and owner baselines stay excluded.
            {"$expr":{"$and":[
                {"$in":[{"$arrayElemAt":[{"$split":["$_id", ":"]}, 0]}, ["request-turn", "stop"]]},
                {"$in":[{"$arrayElemAt":[{"$split":["$_id", ":"]}, 1]}, &closure.agents]}
            ]}}
        ]},
    }
}

// formal: core — Refuse the archive when the server finds one such row. | retirement_archive::selection_rules::archive_rows_absent
async fn refuse_any(
    db: &Database,
    name: &str,
    filter: Document,
    limit: Duration,
    session: &mut ClientSession,
) -> Result<()> {
    let found = db
        .collection::<Document>(name)
        .find_one(filter)
        .projection(doc! {"_id":1})
        .max_time(limit)
        .session(&mut *session)
        .await
        .map_err(|_| REFUSED)?;
    if archive_rows_absent(found.is_some()) {
        Ok(())
    } else {
        Err(REFUSED)
    }
}

// formal: blocked — Check the shape of every row that is not a plain record. | MongoDB cursor and document decoder | The server selects the rows by other_version and require_known_shape checks each of them; the first refusal ends the scan. | store::retirement_archive::tests::census_tests::documents::document_origin_annotation_cannot_archive_another_accounts_body
async fn require_known_document_shapes(
    db: &Database,
    name: &str,
    known_deletion: DeletionCheck,
    session: &mut ClientSession,
) -> Result<()> {
    let mut rows = db
        .collection::<Document>(name)
        .find(other_version())
        .batch_size(16)
        .max_time(ROW_LIMIT)
        .session(&mut *session)
        .await
        .map_err(|_| REFUSED)?;
    while rows.advance(&mut *session).await.map_err(|_| REFUSED)? {
        let row = rows.deserialize_current().map_err(|_| REFUSED)?;
        require_known_shape(&row, known_deletion)?;
    }
    Ok(())
}

/// Require a known deletion record.
// formal: blocked — Refuse a row that the document decoder does not know as a deletion record. | Document decoder | The decoder belongs to the application; the test passes a known and an unknown row. | retirement_archive_selection::only_a_known_deletion_record_passes
pub fn require_known_shape(row: &Document, known_deletion: DeletionCheck) -> Result<()> {
    if known_deletion(row)? {
        Ok(())
    } else {
        Err(REFUSED)
    }
}

// formal: no decision — Ask for one of these identities in any of these fields.
fn fields(paths: &[&str], ids: &[String]) -> Document {
    let clauses: Vec<_> = paths
        .iter()
        .map(|path| {
            let mut clause = Document::new();
            clause.insert(*path, doc! {"$in":ids});
            clause
        })
        .collect();
    doc! {"$or":clauses}
}

/// Collect every identity of the Sandbox from its live and retained records.
// formal: core — Join the live resources in the order of their parents, then follow the retained records and the commands. | retirement_archive::selection_rules::archive_resource_accepted
pub async fn identities<P: ArchivePort>(
    db: &Database,
    sandbox: &str,
    session: &mut ClientSession,
    port: &P,
    read_provenance: ProvenanceReader,
) -> Result<Closure> {
    let parent = db
        .collection::<Document>(SANDBOXES)
        .find_one(doc! {"_id":sandbox})
        .session(&mut *session)
        .await
        .map_err(|_| REFUSED)?
        .ok_or(REFUSED)?;
    let owner = port.read_sandbox(&parent)?.owner.to_string();
    let mut ids = BTreeSet::from([sandbox.to_string()]);
    let mut agents = BTreeSet::new();
    for kind in [
        ResourceKind::Workspace,
        ResourceKind::Worktree,
        ResourceKind::Agent,
    ] {
        let mut cursor = db
            .collection::<Document>(archive_resource_collection(kind))
            .find(doc! {"$or":[{"sandbox_id":sandbox},{"record.sandbox_id":sandbox}]})
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?;
        while cursor.advance(&mut *session).await.map_err(|_| REFUSED)? {
            let document = cursor.deserialize_current().map_err(|_| REFUSED)?;
            let id = document.get_str("_id").map_err(|_| REFUSED)?;
            let resource = read_resource(port, db, kind, &document, session).await?;
            join_resource(&mut ids, sandbox, id, &resource)?;
            agents.extend(resource.agent);
        }
    }
    Lineage {
        ids: &mut ids,
        agents: &mut agents,
    }
    .extend(db, sandbox, session, read_provenance)
    .await?;
    let agents: Vec<_> = agents.into_iter().collect();
    let commands = command_ids(db, &agents, session).await?;
    Ok(Closure {
        sandbox: vec![sandbox.into()],
        owner,
        agents,
        resources: ids.into_iter().collect(),
        commands,
    })
}

/// Read the parents of one live resource. An Agent must have a complete log.
#[doc(hidden)]
// formal: blocked — Read the row with the reader of its own kind and name its parents. | BSON and Layer 2 records | archive_resource_accepted decides over the named parents; the test reads one row of each kind. | retirement_archive_selection::a_resource_is_read_as_its_own_kind
pub async fn read_resource<P: ArchivePort>(
    port: &P,
    db: &Database,
    kind: ResourceKind,
    row: &Document,
    session: &mut ClientSession,
) -> Result<StoredResource> {
    match kind {
        ResourceKind::Workspace => {
            let value = read_workspace(row).map_err(|_| REFUSED)?;
            Ok(StoredResource {
                sandbox: value.sandbox_id.to_string(),
                workspace: None,
                worktree: None,
                agent: None,
            })
        }
        ResourceKind::Worktree => {
            let value = read_worktree(row).map_err(|_| REFUSED)?;
            Ok(StoredResource {
                sandbox: value.sandbox_id.to_string(),
                workspace: Some(value.workspace_id.to_string()),
                worktree: None,
                agent: None,
            })
        }
        ResourceKind::Agent => read_agent_with_log(port, db, row, session).await,
    }
}

// formal: core — Refuse an Agent whose log is quarantined, has a gap or names other resources at its creation. | BSON, MongoDB driver and Layer 2 Agent | Scan the whole log in the session of the archive. Also decided by retirement_archive::lineage_rules::archive_lineage_creation_binds. | retirement_archive::selection_rules::archive_agent_log_open
async fn read_agent_with_log<P: ArchivePort>(
    port: &P,
    db: &Database,
    row: &Document,
    session: &mut ClientSession,
) -> Result<StoredResource> {
    let value = P::Reads::read_agent(row).map_err(|_| REFUSED)?;
    if !archive_agent_log_open(row.contains_key(QUARANTINE_FIELD)) {
        return Err(REFUSED);
    }
    scan_collection::<P::Reads, _>(
        &db.collection("agent_log"),
        port.scan_counters(),
        ScanCaller::RecoveryProof,
        (&value.id, value.conversation.last_seq),
        session,
        |entry| require_own_creation(&entry, &value),
    )
    .await
    .map_err(|_| REFUSED)?;
    Ok(StoredResource {
        sandbox: value.sandbox_id.to_string(),
        workspace: Some(value.workspace_id.to_string()),
        worktree: Some(value.worktree_id.to_string()),
        agent: Some(value.id.to_string()),
    })
}

/// Join one live resource to the identities of its Sandbox.
// formal: core — Refuse a resource of another Sandbox, one with an unknown parent, a second one with the same name and one over the limit. | retirement_archive::selection_rules::archive_resource_accepted
pub fn join_resource(
    ids: &mut BTreeSet<String>,
    sandbox: &str,
    id: &str,
    resource: &StoredResource,
) -> Result<()> {
    let workspace = resource.workspace.as_ref().map(|id| ids.contains(id));
    let worktree = resource.worktree.as_ref().map(|id| ids.contains(id));
    let new = ids.insert(id.to_string());
    if archive_resource_accepted(
        resource.sandbox == sandbox,
        workspace,
        worktree,
        new,
        ids.len(),
    ) {
        Ok(())
    } else {
        Err(REFUSED)
    }
}

// formal: core — Collect the commands of these Agents and refuse more than the limit. | retirement_archive::lineage_rules::archive_lineage_fits
async fn command_ids(
    db: &Database,
    agents: &[String],
    session: &mut ClientSession,
) -> Result<Vec<String>> {
    let mut commands = Vec::new();
    let mut cursor = db
        .collection::<Document>("agent_commands")
        .find(fields(&["agent_id"], agents))
        .session(&mut *session)
        .await
        .map_err(|_| REFUSED)?;
    while cursor.advance(&mut *session).await.map_err(|_| REFUSED)? {
        let row = cursor.deserialize_current().map_err(|_| REFUSED)?;
        commands.push(row.get_str("_id").map_err(|_| REFUSED)?.to_string());
        if !archive_lineage_fits(commands.len()) {
            return Err(REFUSED);
        }
    }
    Ok(commands)
}
