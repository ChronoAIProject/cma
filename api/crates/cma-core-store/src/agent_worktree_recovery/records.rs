//! Recovery snapshots, quota/cleanup fences and exact ambiguous-commit evidence.

use layer2_core::sandbox::{
    store::{AgentControlStoreError as Domain, SandboxStoreError},
    Agent, AgentWorktreeRecoveryMutation, Sandbox, Workspace, Worktree,
};
use layer2_core::{AgentId, Caller, Capability};
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    options::ReadConcern,
    Client,
};

use super::rules::{
    agent_lock_terms, agent_proves_recovery, agent_write, lock_path, parent_lock_terms,
    parents_prove_recovery, predecessor_fence, recovery_is_proved, recovery_is_visible,
    workspace_lock_terms, worktree_lock_terms, AgentWrite, LockTerm, RecoveredAgent,
    RecoveryCaller, RecoveryParents,
};
use super::{RecoveredPublication, RecoveryReaders, RecoveryWriter};
use crate::agent_log_segments::{
    publication, read_format, transaction_scope::TransactionScope, TransactionLogError,
};
use crate::agent_log_storage::{
    legacy_append::carry_integrity_for_revision, publication_admission::PublicationIdentity,
};
use crate::compared::rules::Compared;
use crate::conversation_checkpoint_storage::carry_fields as carry_checkpoint_fields;
use crate::sandbox_storage::{agent_records::agent_replacement_fields, record_bson, signed};
use crate::work_lease_update::{replacement, OWN_RUNTIME_VERSIONS};
use crate::work_schema::envelope::query;
use crate::workspaces::{read_workspace, workspace_replacement_fields};
use crate::worktrees::{
    read_worktree, rules::cas_matched_one, worktree_document, worktree_replacement_fields,
};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub enum ApplyError {
    Domain(Domain),
    Driver(mongodb::error::Error),
}
impl From<Domain> for ApplyError {
    // formal: no decision — Wrap the refusal without changing it.
    fn from(error: Domain) -> Self {
        Self::Domain(error)
    }
}
impl From<mongodb::error::Error> for ApplyError {
    // formal: no decision — Wrap the driver error without changing it.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}
impl From<SandboxStoreError> for ApplyError {
    // formal: blocked — Preserve absent, credit-restricted, changed and corrupt refusals, and report other store failures as unavailable with their text. | layer2_core SandboxStoreError and AgentControlStoreError | Neither error type has a specification here. | agent_worktree_recovery::each_store_failure_keeps_its_answer
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(match error {
            SandboxStoreError::NotFound => Domain::NotFound,
            SandboxStoreError::CreditRestricted => Domain::CreditRestricted,
            SandboxStoreError::Conflict => Domain::Conflict,
            SandboxStoreError::Corrupt(detail) => Domain::Corrupt(detail),
            other => Domain::Unavailable(other.to_string()),
        })
    }
}
impl From<TransactionLogError> for ApplyError {
    // formal: blocked — Keep a refusal and a driver error of the Agent log apart. | MongoDB driver errors | Both sides carry errors of other crates. | agent_worktree_recovery::each_store_failure_keeps_its_answer
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => error.into(),
            TransactionLogError::Driver(error) => error.into(),
        }
    }
}

/// The four records of one recovery, as one transaction read them.
pub struct Snapshot {
    pub row: Document,
    pub agent: Agent,
    pub worktree: Worktree,
    pub workspace: Workspace,
    pub sandbox: Sandbox,
}

// formal: core — Read the Agent for a caller who may see it, then its Worktree, Workspace and Sandbox. | MongoDB transaction and BSON | Each record comes from its own reader. An absent parent is a recovery conflict. | agent_worktree_recovery::rules::recovery_is_visible
pub async fn load(
    store: &CoreStore,
    id: &AgentId,
    caller: &Caller,
    readers: RecoveryReaders,
    scope: &mut TransactionScope<'_>,
) -> Result<Snapshot, ApplyError> {
    let document = scope
        .find_one(&store.agents(), doc! {"_id":id.as_str()})
        .await?
        .ok_or(Domain::NotFound)?;
    let agent = (readers.agent)(&document)?;
    if !recovery_is_visible(RecoveryCaller {
        controls_any: caller.authorization.allows(Capability::ControlAnySandbox),
        uses_own: caller.authorization.allows(Capability::UseOwnSandboxes),
        subject: caller.subject.as_str(),
        owner: agent.owner.as_str(),
    }) {
        return Err(Domain::NotFound.into());
    }
    let worktree = scope
        .find_one(
            &store.worktree_rows(),
            doc! {"_id":agent.worktree_id.as_str()},
        )
        .await?
        .ok_or(Domain::WorktreeRecoveryConflict)?;
    let workspace = scope
        .find_one(
            &store.workspace_rows(),
            doc! {"_id":agent.workspace_id.as_str()},
        )
        .await?
        .ok_or(Domain::WorktreeRecoveryConflict)?;
    let sandbox = scope
        .find_one(&store.sandboxes(), doc! {"_id":agent.sandbox_id.as_str()})
        .await?
        .ok_or(Domain::WorktreeRecoveryConflict)?;
    Ok(Snapshot {
        row: document,
        agent,
        worktree: read_worktree(&worktree)?,
        workspace: read_workspace(&workspace)?,
        sandbox: (readers.sandbox)(&sandbox)?,
    })
}

/// The observed values that the filters of a recovery compare.
#[derive(Clone, Copy, Default)]
struct Observed<'a> {
    id: &'a str,
    revision: u64,
    agent: &'a str,
    next_number: u64,
    last_sequence: u64,
}

// formal: core — Write each term under its stored path with its observed value. | BSON Document | Decided by the caller which terms apply. Also decided by cma_kit_mongo::integer::signed_value. | agent_worktree_recovery::rules::lock_path
fn lock_filter(terms: &[LockTerm], observed: Observed<'_>) -> Result<Document, Domain> {
    let number = |value, field| signed(value, field).map_err(Domain::Corrupt);
    let mut filter = Document::new();
    for term in terms {
        let value = match term {
            LockTerm::Id => Bson::from(observed.id),
            LockTerm::Version => Bson::from(DOCUMENT_SCHEMA_VERSION),
            LockTerm::Revision => number(observed.revision, "worktree recovery revision")?.into(),
            LockTerm::Absent(_) => doc! {"$exists": false}.into(),
            LockTerm::ChildAgent => Bson::from(observed.agent),
            LockTerm::NextNumber => number(observed.next_number, "worktree number")?.into(),
            LockTerm::LastSequence | LockTerm::RecordedSequence => {
                number(observed.last_sequence, "agent log sequence")?.into()
            }
        };
        filter.insert(lock_path(*term), value);
    }
    Ok(filter)
}

/// The Sandbox or the Workspace that a recovery fences.
// formal: core — Select one parent as it was read, outside both cleanups. | BSON Document | agent_worktree_recovery::records::lock_filter writes the terms. | agent_worktree_recovery::rules::parent_lock_terms
pub fn parent_filter(id: &str, revision: u64) -> Result<Document, Domain> {
    let observed = Observed {
        id,
        revision,
        ..Observed::default()
    };
    lock_filter(&parent_lock_terms(), observed)
}

/// The Worktree that the failed Agent gives up.
// formal: core — Select the Worktree as it was read, while it belongs to this Agent. | BSON Document | agent_worktree_recovery::records::lock_filter writes the terms. | agent_worktree_recovery::rules::worktree_lock_terms
pub fn worktree_filter(worktree: &Worktree, agent: &Agent) -> Result<Document, Domain> {
    let observed = Observed {
        id: worktree.id.as_str(),
        revision: worktree.revision,
        agent: agent.id.as_str(),
        ..Observed::default()
    };
    lock_filter(&worktree_lock_terms(), observed)
}

/// The Workspace that gives its next Worktree number.
// formal: core — Select the Workspace as it was read, at its next Worktree number. | BSON Document | agent_worktree_recovery::records::lock_filter writes the terms. | agent_worktree_recovery::rules::workspace_lock_terms
pub fn workspace_filter(workspace: &Workspace) -> Result<Document, Domain> {
    let observed = Observed {
        id: workspace.id.as_str(),
        revision: workspace.revision,
        next_number: workspace.next_worktree_number,
        ..Observed::default()
    };
    lock_filter(&workspace_lock_terms(), observed)
}

/// The failed Agent, before the guard of its last fence.
// formal: core — Select the Agent as it was read, at its last log sequence and with the operation that its row has. | BSON Document | agent_worktree_recovery::records::lock_filter writes the terms. | agent_worktree_recovery::rules::agent_lock_terms
pub fn agent_filter(row: &Document, agent: &Agent) -> Result<Document, Domain> {
    let observed = Observed {
        id: agent.id.as_str(),
        revision: agent.revision,
        last_sequence: agent.conversation.last_seq,
        ..Observed::default()
    };
    let mut filter = lock_filter(&agent_lock_terms(), observed)?;
    if let Some(lease) = row.get("op_lease") {
        filter.insert("op_lease", lease);
    }
    Ok(filter)
}

// formal: core — Fence the Sandbox, then the Workspace, each at the revision that was read. | MongoDB transaction | The two fences exclude another admission and a removal. | worktrees::rules::cas_matched_one
pub async fn fence_parents(
    store: &CoreStore,
    current: &Snapshot,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let sandbox = parent_filter(current.sandbox.id.as_str(), current.sandbox.revision)?;
    let result = scope
        .update_one(
            &store.sandboxes(),
            query(sandbox),
            doc! {"$inc":{"workspace_admission_fence":1_i64}},
        )
        .await?;
    if !cas_matched_one(result.matched_count) {
        return Err(Domain::Conflict.into());
    }
    let workspace = parent_filter(current.workspace.id.as_str(), current.workspace.revision)?;
    let result = scope
        .update_one(
            &store.workspace_rows(),
            query(workspace),
            doc! {"$inc":{"removal_lock_fence":1_i64}},
        )
        .await?;
    if !cas_matched_one(result.matched_count) {
        return Err(Domain::Conflict.into());
    }
    Ok(())
}

// formal: core — Write the Agent, the kept Worktree, the Workspace and the new Worktree of one plan. | MongoDB transaction and the Agent log writer of the application | Each update must match the row that was read. Also decided by agent_worktree_recovery::rules::predecessor_fence, worktrees::rules::cas_matched_one. | agent_worktree_recovery::rules::agent_write
pub async fn replace<C: Sync>(
    store: &CoreStore,
    writer: &RecoveryWriter<'_, C>,
    current: &Snapshot,
    next: &AgentWorktreeRecoveryMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let mut agent = (writer.failed_agent_filter)(
        current.agent.id.as_str(),
        predecessor_fence(current.agent.operation_fence()),
        agent_filter(&current.row, &current.agent)?,
    )
    .map_err(Domain::Corrupt)?;
    let successor = next.agent.operation_lease().ok_or(Domain::Conflict)?;
    let mut agent_fields = agent_replacement_fields(&next.agent)?;
    agent_fields.insert("op_lease", record_bson(successor).map_err(Domain::Corrupt)?);
    carry_checkpoint_fields(&current.row, &current.agent, &next.agent, &mut agent_fields)?;
    match agent_write(read_format(&current.row)?) {
        AgentWrite::Publication => {
            let operation = PublicationIdentity {
                key: successor
                    .effect_keys(next.agent.id.as_str())
                    .supervisor_operation_key("admit_agent_worktree_recovery")
                    .to_string(),
                fingerprint: publication::request_digest(&(successor, &next.successor_worktree))?,
                appended_at: next.agent.updated_at.clone(),
            };
            let publication = RecoveredPublication {
                operation,
                current: &current.agent,
                next: &next.agent,
                result_digest: publication::result_digest(&(&next.agent, successor))?,
                filter: agent,
                fields: agent_fields,
            };
            (writer.publish)(writer.store, scope, publication).await?;
        }
        AgentWrite::Replacement => {
            agent.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
            carry_integrity_for_revision(
                &current.row,
                &current.agent,
                &next.agent,
                &mut agent_fields,
            )?;
            let result = scope
                .update_one(&store.agents(), agent, doc! {"$set":agent_fields})
                .await?;
            if !cas_matched_one(result.matched_count) {
                return Err(Domain::Conflict.into());
            }
        }
    }
    let result = scope
        .update_one(
            &store.worktree_rows(),
            worktree_filter(&current.worktree, &current.agent)?,
            doc! {"$set":worktree_replacement_fields(&next.retained_worktree)?},
        )
        .await?;
    if !cas_matched_one(result.matched_count) {
        return Err(Domain::Conflict.into());
    }
    let workspace = query(workspace_filter(&current.workspace)?);
    let fields = workspace_replacement_fields(&next.workspace)?;
    let result = scope
        .update_one(
            &store.workspace_rows(),
            workspace,
            replacement(fields, OWN_RUNTIME_VERSIONS)?,
        )
        .await?;
    if !cas_matched_one(result.matched_count) {
        return Err(Domain::Conflict.into());
    }
    scope
        .insert_one(
            &store.worktree_rows(),
            worktree_document(&next.successor_worktree)?,
        )
        .await?;
    Ok(())
}

/// Prove the exact change of an uncertain commit at one durable snapshot.
// formal: core — Accept the stored Agent only when all five records prove the written recovery. | MongoDB snapshot session and domain equality | Worktree equality compares both Worktrees. Also decided by agent_worktree_recovery::rules::parents_prove_recovery, agent_worktree_recovery::rules::agent_proves_recovery. | agent_worktree_recovery::rules::recovery_is_proved
pub async fn reconcile(
    client: &Client,
    store: &CoreStore,
    readers: RecoveryReaders,
    expected: &AgentWorktreeRecoveryMutation,
    timestamp: Timestamp,
) -> Result<Agent, Domain> {
    let mut session = client
        .start_session()
        .snapshot(true)
        .snapshot_time(timestamp)
        .await
        .map_err(|error| Domain::Unavailable(error.to_string()))?;
    let result: Result<Agent, ApplyError> = async {
        let document = store
            .agents()
            .find_one(doc! {"_id":expected.agent.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let current = (readers.agent)(&document)?;
        let retained = store
            .worktree_rows()
            .find_one(doc! {"_id":expected.retained_worktree.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let successor = store
            .worktree_rows()
            .find_one(doc! {"_id":expected.successor_worktree.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let workspace = store
            .workspace_rows()
            .find_one(doc! {"_id":expected.workspace.id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let workspace = read_workspace(&workspace)?;
        let sandbox = store
            .sandboxes()
            .find_one(doc! {"_id":expected.agent.sandbox_id.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?
            .ok_or(Domain::WorktreeRecoveryConflict)?;
        let sandbox = (readers.sandbox)(&sandbox)?;
        let found = RecoveryParents {
            workspace: workspace.id.as_str(),
            workspace_owner: workspace.owner.as_str(),
            workspace_sandbox: workspace.sandbox_id.as_str(),
            workspace_revision: workspace.revision,
            next_number: workspace.next_worktree_number,
            sandbox: sandbox.id.as_str(),
            sandbox_owner: sandbox.owner.as_str(),
        };
        let written = RecoveryParents {
            workspace: expected.workspace.id.as_str(),
            workspace_owner: expected.workspace.owner.as_str(),
            workspace_sandbox: expected.workspace.sandbox_id.as_str(),
            workspace_revision: expected.workspace.revision,
            next_number: expected.workspace.next_worktree_number,
            sandbox: expected.agent.sandbox_id.as_str(),
            sandbox_owner: expected.agent.owner.as_str(),
        };
        if !parents_prove_recovery(found, written) {
            return Err(Domain::WorktreeRecoveryConflict.into());
        }
        let found = RecoveredAgent {
            agent: Compared {
                actual: &current,
                expected: &expected.agent,
                equal: readers.same_agent,
            },
            revision: current.revision,
            written_revision: expected.agent.revision,
            lease: Compared {
                actual: &current.operation_lease(),
                expected: &expected.agent.operation_lease(),
                equal: PartialEq::eq,
            },
            recoveries: Compared {
                actual: &current.work.worktree_recoveries,
                expected: &expected.agent.work.worktree_recoveries,
                equal: PartialEq::eq,
            },
        };
        let proved = recovery_is_proved(
            agent_proves_recovery(found),
            || read_worktree(&retained).map(|stored| stored == expected.retained_worktree),
            || read_worktree(&successor).map(|stored| stored == expected.successor_worktree),
        )?;
        if !proved {
            return Err(Domain::WorktreeRecoveryConflict.into());
        }
        Ok(current)
    }
    .await;
    result.map_err(unproved)
}

/// The answer of a commit that its evidence did not prove.
// formal: blocked — Report corrupt evidence, and leave the commit unknown after every other failure. | layer2_core AgentControlStoreError and MongoDB driver errors | Neither error type has a specification here. | agent_worktree_recovery::a_commit_stays_unknown_without_its_exact_evidence
pub fn unproved(error: ApplyError) -> Domain {
    match error {
        ApplyError::Domain(Domain::Corrupt(detail)) => Domain::Corrupt(detail),
        _ => Domain::Unavailable("agent worktree recovery commit remains unknown".into()),
    }
}
