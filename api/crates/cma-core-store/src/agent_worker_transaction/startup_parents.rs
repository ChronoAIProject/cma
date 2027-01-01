//! Check the parents and the receiver of a starting Agent, and pin them for one transaction.
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{execution_authority, OwnershipToken, PROTOCOL_VERSION},
    sandbox::{
        store::{AgentStartupClaim, SandboxStoreError},
        Agent, Sandbox,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use crate::{
    agent_log_segments::startup_failure::{
        claim::StartupHierarchy, lineage::same_startup_parent_identity,
    },
    guarded::GuardedWriteError,
    work_publication::FenceError,
    workspaces::read_workspace,
    worktrees::{read_worktree, rules::cas_matched_one},
    CoreStore,
};

pub mod rules;
use rules::{
    owned_commit, parent_lease_fence, parents_live, parents_unchanged, receiver_named,
    NamedReceiver, ParentLease, ParentLeaseRefusal, StartingParents,
};

/// Read a stored Sandbox row in the versions of the application.
pub type ReadSandbox = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

/// Write the owner row of this token on the session, so that a takeover conflicts with the caller.
/// The answer says whether the row still names the token.
pub type FenceOwner<S> = for<'a> fn(
    &'a S,
    &'a OwnershipToken,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, GuardedWriteError>>;

/// The unchanged row of one parent.
struct PinnedParent<'a> {
    rows: Collection<Document>,
    id: &'a str,
    owner: &'a str,
    status: &'static str,
    revision: u64,
    fence: Option<u64>,
}

impl PinnedParent<'_> {
    // formal: blocked — Match a parent that is still as it was read, outside every cleanup. | BSON | A parent without a lease is matched without a fence. | startup_parents::every_parent_is_pinned_as_it_was_read
    fn filter(&self) -> Result<Document, GuardedWriteError> {
        Ok(doc! {
            "_id": self.id,
            "owner": self.owner,
            "status": self.status,
            "revision": i64::try_from(self.revision).map_err(invalid)?,
            "op_lease.op_fence": record_bson(&self.fence).map_err(invalid)?,
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "channel_reuse_cleanup_execution": {"$exists": false},
            "ledger_maintenance": {"$exists": false},
        })
    }
}

impl CoreStore {
    /// The live parents of this Agent, below a Workspace of the same owner with a resolved commit.
    // formal: core — Start only below a Workspace of the owner of the Sandbox, with its commit. | MongoDB driver and typed parent records | Read the live parents first. | agent_worker_transaction::startup_parents::rules::owned_commit
    pub async fn startup_hierarchy(
        &self,
        agent: &Agent,
        read_sandbox: ReadSandbox,
        session: &mut ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        let found = self
            .read_startup_hierarchy(agent, read_sandbox, session)
            .await?;
        Ok(found.filter(|parents| {
            let workspace = &parents.workspace;
            owned_commit(
                workspace.owner.as_str(),
                parents.sandbox.owner.as_str(),
                workspace.resolved_commit.is_some(),
            )
        }))
    }

    /// The live parents of this Agent, also below a Workspace of another owner. The end of a
    /// failed startup reports such a Workspace.
    // formal: core — Read the three parents in one session, and give them only while they are live and belong together. | MongoDB driver and typed parent records | Each row is decoded before the next one is read. | agent_worker_transaction::startup_parents::rules::parents_live
    pub async fn read_startup_hierarchy(
        &self,
        agent: &Agent,
        read_sandbox: ReadSandbox,
        session: &mut ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        let sandbox = self
            .sandboxes()
            .find_one(doc! {"_id": agent.sandbox_id.as_str()})
            .session(&mut *session)
            .await?
            .map(|row| {
                let sandbox = read_sandbox(&row).map_err(invalid)?;
                Ok::<_, GuardedWriteError>((sandbox, parent_fence(&row)?))
            })
            .transpose()?;
        let workspace = self
            .workspace_rows()
            .find_one(doc! {"_id": agent.workspace_id.as_str()})
            .session(&mut *session)
            .await?
            .map(|row| {
                let workspace = read_workspace(&row).map_err(invalid)?;
                Ok::<_, GuardedWriteError>((workspace, parent_fence(&row)?))
            })
            .transpose()?;
        let worktree = self
            .worktree_rows()
            .find_one(doc! {"_id": agent.worktree_id.as_str()})
            .session(&mut *session)
            .await?
            .map(|row| read_worktree(&row))
            .transpose()
            .map_err(invalid)?;
        let (Some((sandbox, sandbox_fence)), Some((workspace, workspace_fence)), Some(worktree)) =
            (sandbox, workspace, worktree)
        else {
            return Ok(None);
        };
        let live = parents_live(&StartingParents {
            agent: agent.id.as_str(),
            agent_owner: agent.owner.as_str(),
            sandbox: sandbox.id.as_str(),
            sandbox_owner: sandbox.owner.as_str(),
            sandbox_status: sandbox.status,
            has_runtime: sandbox.runtime.is_some(),
            workspace: workspace.id.as_str(),
            workspace_sandbox: workspace.sandbox_id.as_str(),
            workspace_status: workspace.status,
            worktree_agent: worktree.agent_id.as_ref().map(AgentId::as_str),
            worktree_owner: worktree.owner.as_str(),
            worktree_sandbox: worktree.sandbox_id.as_str(),
            worktree_workspace: worktree.workspace_id.as_str(),
            worktree_status: worktree.status,
        });
        Ok(live.then_some(StartupHierarchy {
            sandbox,
            sandbox_fence,
            workspace,
            workspace_fence,
            worktree,
        }))
    }

    /// Write all three parents in the transaction that starts the Agent, so that a pause, a removal
    /// of a child or the admission of a cleanup conflicts with it.
    // formal: core — Pin each parent as it was read, and stop at the first one that changed. | MongoDB driver | Sandbox, Workspace and Worktree are written in this order. | worktrees::rules::cas_matched_one
    pub async fn pin_startup_hierarchy(
        &self,
        hierarchy: &StartupHierarchy,
        session: &mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        let StartupHierarchy {
            sandbox,
            workspace,
            worktree,
            ..
        } = hierarchy;
        for parent in [
            PinnedParent {
                rows: self.sandboxes(),
                id: sandbox.id.as_str(),
                owner: sandbox.owner.as_str(),
                status: "active",
                revision: sandbox.revision,
                fence: hierarchy.sandbox_fence,
            },
            PinnedParent {
                rows: self.workspace_rows(),
                id: workspace.id.as_str(),
                owner: workspace.owner.as_str(),
                status: "ready",
                revision: workspace.revision,
                fence: hierarchy.workspace_fence,
            },
            PinnedParent {
                rows: self.worktree_rows(),
                id: worktree.id.as_str(),
                owner: worktree.owner.as_str(),
                status: worktree.status.name(),
                revision: worktree.revision,
                fence: None,
            },
        ] {
            let pin = doc! {"$inc": {"agent_startup_publication_fence": 1_i64}};
            let written = parent
                .rows
                .update_one(parent.filter()?, pin)
                .session(&mut *session)
                .await?;
            if !cas_matched_one(written.matched_count) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The fence of the operation that holds this parent.
// formal: core — Read no fence without a lease, and refuse a lease without a readable fence. | BSON getters and error text | Both stored integer widths are read. | agent_worker_transaction::startup_parents::rules::parent_lease_fence
pub fn parent_fence(row: &Document) -> Result<Option<u64>, GuardedWriteError> {
    let stored = match row.get("op_lease") {
        None | Some(Bson::Null) => ParentLease::Absent,
        Some(Bson::Document(lease)) => ParentLease::Fence(
            lease
                .get_i64("op_fence")
                .or_else(|_| lease.get_i32("op_fence").map(i64::from))
                .map_err(invalid)?,
        ),
        Some(_) => ParentLease::Unreadable,
    };
    parent_lease_fence(stored).map_err(|refusal| {
        invalid(match refusal {
            ParentLeaseRefusal::Unreadable => "invalid parent lifecycle lease",
            ParentLeaseRefusal::Negative => "out of range integral type conversion attempted",
        })
    })
}

/// Whether these parents are the claimed ones, with the same resolved commit.
// formal: core — Compare what never changes below a startup, and the commit of the Workspace. | Typed parent records | Also decided by agent_log_segments::startup_failure::lineage::rules::same_parents. | agent_worker_transaction::startup_parents::rules::parents_unchanged
pub fn same_startup_parents(hierarchy: &StartupHierarchy, claim: &AgentStartupClaim) -> bool {
    parents_unchanged(
        same_startup_parent_identity(hierarchy, claim),
        hierarchy.workspace.resolved_commit.as_deref(),
        claim.workspace.resolved_commit.as_deref(),
    )
}

/// Keep the receiver of a startup with its member until the transaction of the caller ends.
/// `fence` is present while every Agent belongs to one instance.
// formal: core — Admit a startup only for the receiver that this process still serves, before and after its fence. | Rust task-local authority and clock | Without owned Agents nothing is read or written. | agent_worker_transaction::startup_parents::rules::receiver_named
pub async fn fence_startup_receiver<S: Sync>(
    store: &S,
    fence: Option<FenceOwner<S>>,
    asked: NamedReceiver<'_>,
    session: &mut ClientSession,
) -> Result<bool, GuardedWriteError> {
    let Some(fence) = fence else {
        return Ok(receiver_named(&asked, None, PROTOCOL_VERSION));
    };
    let Some(authority) = execution_authority().filter(|authority| authority.is_current()) else {
        return Ok(false);
    };
    let token = &authority.token;
    let served = NamedReceiver {
        agent: token.agent_id.as_str(),
        member: &token.instance_id,
        epoch: Some(token.epoch),
    };
    if !receiver_named(&asked, Some((&served, token.protocol)), PROTOCOL_VERSION) {
        return Ok(false);
    }
    if !fence(store, token, session).await? {
        return Ok(false);
    }
    Ok(authority.is_current())
}

/// Whether the owner row still names a token after its write.
// formal: blocked — Only a conflict says that the row names another owner. | Error types with a MongoDB driver payload | Every other refusal ends the transaction with its text or its driver error. | startup_parents::only_a_conflict_names_another_owner
pub fn owner_named(fenced: Result<(), FenceError>) -> Result<bool, GuardedWriteError> {
    match fenced {
        Ok(()) => Ok(true),
        Err(FenceError::Domain(SandboxStoreError::Conflict)) => Ok(false),
        Err(FenceError::Domain(error)) => Err(invalid(error)),
        Err(FenceError::Driver(error)) => Err(error.into()),
    }
}

// formal: blocked — Report an unreadable parent with the text of its reader. | Rust formatting | The text is kept. | startup_parents::a_parent_lease_has_a_readable_fence
fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
