//! The parent revisions and the native identity belong to the same publication.
use super::{
    change, publisher,
    rules::{
        judged_worktree, original_work_continues, replacement_answer, source_continues,
        stored_rows, Replacement,
    },
    worker_lease,
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_log_segments::{
        publication::request_digest,
        transaction_scope::TransactionScope,
        writer_gate::{
            rules::{pending_gate_continues, pending_gate_order},
            select_and_fence,
        },
        TransactionLogError,
    },
    agent_log_storage::{
        publication_admission::fingerprint, rollout_slots::rules::slot_fingerprint_matches,
    },
    agent_worker_transaction::{
        adoption_witness::{
            pending_step, startup_publication, step_facts, unavailable, unresolved, Witness,
        },
        skill_result::rules::stored_parent,
    },
    sandbox_storage::signed,
    workspaces::read_workspace,
    worktrees::read_worktree,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::CapacityRecoveryContext,
    store::{
        validate_agent_work_mutation, AgentWorkMutation, AgentWorkPublicationLineage,
        AgentWorkPublicationParents, SandboxStoreError,
    },
    Agent, Sandbox, Workspace, Worktree,
};
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession, Collection,
};

/// The three parents of one Agent, read in one transaction.
pub struct Lineage {
    sandbox: Sandbox,
    workspace: Workspace,
    worktree: Worktree,
}

/// Whether a new writer may take over the row of this Agent.
// formal: core — Judge the stored witness, compare the retained lineage and then fence both writer gates in their order. | MongoDB driver and session of the caller | The first refusal ends the work. Also decided by agent_worker_transaction::pending_adoption::rules::replacement_answer and agent_log_segments::writer_gate::rules::pending_gate_continues. | agent_log_segments::writer_gate::rules::pending_gate_order
pub async fn fence_replacement(
    store: &CoreStore,
    row: &Document,
    current: &Agent,
    sandbox: &Sandbox,
    adoption: bool,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    if !pending_step(current) {
        return Ok(true);
    }
    let witness = Witness::read(row).map_err(|_| unavailable())?;
    let retained = match &witness {
        Some(witness) => Some((
            witness.replacement_fence(current, adoption)?,
            &witness.lineage,
        )),
        None => None,
    };
    let lineage = match replacement_answer(retained) {
        Replacement::Answer(answer) => return Ok(answer),
        Replacement::Compare(lineage) => lineage,
    };
    if !matches_retained(store, current, sandbox, lineage, session).await? {
        return Ok(false);
    }
    let agents = store.agents();
    let database = agents.client().database(&agents.namespace().db);
    for name in pending_gate_order() {
        let proof = select_and_fence(&database, name, current, session).await?;
        if !pending_gate_continues(Some(proof.is_some())) {
            return Ok(false);
        }
    }
    Ok(true)
}

// formal: blocked — Compare the digest of the three stored parents with the retained one. | MongoDB driver, Serde and SHA-256 | Decided by agent_worker_transaction::pending_adoption::rules::stored_rows and agent_log_storage::rollout_slots::rules::slot_fingerprint_matches. | pending_adoption::a_lineage_is_retained_only_with_every_parent_unchanged
async fn matches_retained(
    store: &CoreStore,
    agent: &Agent,
    sandbox: &Sandbox,
    expected: &Binary,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    let workspace = store
        .workspace_rows()
        .find_one(doc! {"_id": agent.workspace_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let worktree = store
        .worktree_rows()
        .find_one(doc! {"_id": agent.worktree_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let Some((workspace, worktree)) = stored_rows(workspace, worktree) else {
        return Ok(false);
    };
    let workspace = read_workspace(&workspace)?;
    let worktree = read_worktree(&worktree)?;
    let digest = request_digest(&(sandbox, &workspace, &worktree))?;
    Ok(slot_fingerprint_matches(
        &fingerprint(&digest),
        &fingerprint(expected),
    ))
}

/// Read the three parents of an Agent, the Sandbox first.
// formal: blocked — Read the three parents in the transaction, then decode them. | MongoDB driver and the row reader of the caller | Decided by agent_worker_transaction::skill_result::rules::stored_parent. | pending_adoption::every_parent_is_read_before_one_is_decoded
pub async fn read(
    store: &CoreStore,
    agent: &Agent,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    scope: &mut TransactionScope<'_>,
) -> Result<Lineage, ApplyError> {
    let sandbox = parent(&store.sandboxes(), agent.sandbox_id.as_str(), scope).await?;
    let workspace = parent(&store.workspace_rows(), agent.workspace_id.as_str(), scope).await?;
    let worktree = parent(&store.worktree_rows(), agent.worktree_id.as_str(), scope).await?;
    Ok(Lineage {
        sandbox: read_sandbox(&sandbox).map_err(ApplyError::Domain)?,
        workspace: read_workspace(&workspace).map_err(ApplyError::Domain)?,
        worktree: read_worktree(&worktree).map_err(ApplyError::Domain)?,
    })
}

// formal: blocked — Read one stored parent; a missing one leaves the publication unresolved. | MongoDB driver | Decided by agent_worker_transaction::skill_result::rules::stored_parent. | pending_adoption::every_parent_is_read_before_one_is_decoded
async fn parent(
    rows: &Collection<Document>,
    id: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<Document, ApplyError> {
    let row = scope
        .find_one(rows, doc! {"_id": id})
        .await
        .map_err(ApplyError::Driver)?;
    stored_parent(row).map_err(|_| unresolved())
}

impl Lineage {
    /// The revisions that the publication has to name.
    // formal: blocked — Copy the three revisions beside the authorized lineage. | Layer 2 publication type | Each revision is copied under the name of its parent. | pending_adoption::every_parent_is_read_before_one_is_decoded
    pub fn revisions(&self) -> AgentWorkPublicationParents {
        AgentWorkPublicationParents {
            sandbox_revision: self.sandbox.revision,
            workspace_revision: self.workspace.revision,
            worktree_revision: self.worktree.revision,
            lineage: AgentWorkPublicationLineage::Authorized,
        }
    }

    /// The digest that a witness keeps of its three parents.
    // formal: blocked — Digest the three parents in their fixed order. | Serde and SHA-256 | Every stored field of the three parents enters the digest. | pending_adoption::a_lineage_is_retained_only_with_every_parent_unchanged
    pub fn proof(&self) -> Result<Binary, SandboxStoreError> {
        request_digest(&(&self.sandbox, &self.workspace, &self.worktree))
    }

    /// Require that this worker continues its own pending step on these parents.
    // formal: core — Require the unchanged source, a valid publication and original work on ready parents. | Layer 2 Agent, validation and clock | Layer 2 validates the publication and classifies the source. Also decided by agent_worker_transaction::pending_adoption::rules::judged_worktree, agent_worker_transaction::pending_adoption::rules::original_work_continues. | agent_worker_transaction::pending_adoption::rules::source_continues
    pub fn require(
        &self,
        current: &Agent,
        mutation: &AgentWorkMutation,
        now: &str,
    ) -> Result<(), ApplyError> {
        if !source_continues(
            &step_facts(current),
            (current.revision, mutation.expected_agent_revision),
            worker_lease(current),
            &publisher(mutation),
            layer2_core::seconds_from_rfc3339(now),
            &change(current, mutation),
        ) {
            return Err(unresolved());
        }
        validate_agent_work_mutation(
            current,
            &self.worktree,
            current.conversation.last_seq,
            mutation,
        )
        .map_err(ApplyError::Domain)?;
        // The claimed lease was proved above. The dry-run classifier otherwise
        // treats every live lease as belonging to a previous holder.
        let mut agent = current.clone();
        agent.hydrate_operation_lease(None);
        let context = CapacityRecoveryContext {
            agent: &agent,
            sandbox: &self.sandbox,
            workspace: &self.workspace,
            worktree: judged_worktree(
                startup_publication(current),
                &self.worktree,
                mutation.worktree.as_ref().map(|change| &change.worktree),
            ),
        };
        if !original_work_continues(context.classify(now).into()) {
            return Err(unresolved());
        }
        Ok(())
    }

    /// Write to each parent at the revision that was read, the Sandbox first.
    // formal: core — Hold the three parents in order, and require each write. | MongoDB driver | The server counts the matched rows. | agent_access_requests::worker_rules::exactly_one_match
    pub async fn fence(
        &self,
        store: &CoreStore,
        current: &Agent,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(), ApplyError> {
        let (sandbox, workspace, worktree) = (&self.sandbox, &self.workspace, &self.worktree);
        for (rows, id, revision) in [
            (store.sandboxes(), sandbox.id.as_str(), sandbox.revision),
            (
                store.workspace_rows(),
                workspace.id.as_str(),
                workspace.revision,
            ),
            (
                store.worktree_rows(),
                worktree.id.as_str(),
                worktree.revision,
            ),
        ] {
            let filter = unchanged(id, revision, current.owner.as_str())?;
            let raise = doc! {"$inc": {"capacity_recovery_fence": 1_i64}};
            let written = scope
                .update_one(&rows, filter, raise)
                .await
                .map_err(ApplyError::Driver)?;
            if !exactly_one_match(written.matched_count) {
                return Err(unresolved());
            }
        }
        Ok(())
    }
}

// formal: blocked — Select a parent of this owner at the revision that was read, without a cleanup. | BSON document builder and Kit integer conversion | Both revisions and both absent cleanup fields are required. A revision above Int64 is unresolved. | pending_adoption::every_parent_is_held_at_its_revision
fn unchanged(id: &str, revision: u64, owner: &str) -> Result<Document, ApplyError> {
    let revision =
        signed(revision, "pending publication parent revision").map_err(|_| unresolved())?;
    Ok(doc! {
        "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision, "record.revision": revision, "owner": owner,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
    })
}
