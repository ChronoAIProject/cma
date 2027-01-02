//! Qualify Workspace removal and stage its numbered lease in the caller transaction.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Sandbox, Workspace,
};
use layer2_core::{SubjectId, WorkspaceId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use crate::sandbox_storage::signed;
use crate::work_claim_authority::workspace_claim;
use crate::work_lease_update::workspace_matches;
use crate::work_schema::envelope::query;
use crate::workspace_admission_retry::ApplyError;
use crate::workspace_prepare_recovery::RecoveryPort;
use crate::workspace_removal_children::RemovalChildren;
use crate::workspaces::read_workspace;
use crate::worktrees::rules::cas_matched_one;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{
    admitted_removal_waits, parent_accepts_removal, parent_has_offline_gates,
    removal_is_left_to_the_runtime, removal_keeps_its_children, removal_lock_terms,
    removal_request, removal_route, retired_parent_is_closed, use_claimed_removal_reader,
    RemovalLockTerm, RemovalParent, RemovalRequest, RemovalRoute, RetiredParent,
};

/// What the application lends beside its parent lock and its readers: the two writes of a removal.
pub trait RemovalPort: RecoveryPort {
    /// The Sandbox field of a native retirement that is under way.
    const RETIREMENT_ACTION: &'static str;
    /// Read the original victim rows under the already claimed removal.
    fn claimed_children<'a>(
        &'a self,
        workspace: &'a Workspace,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<RemovalChildren, ApplyError>>;
    /// Write the new removal and its numbered lease.
    fn stage_removal<'a>(
        &'a self,
        session: &'a mut ClientSession,
        workspace: &'a mut Workspace,
        predecessor: &'a Document,
        previous: Option<&'a ActiveOpLease>,
        children: &'a RemovalChildren,
        now: &'a str,
    ) -> BoxFuture<'a, Result<ActiveOpLease, ApplyError>>;
    /// Write the removed Workspace under its lease.
    fn settle_removal<'a>(
        &'a self,
        session: &'a mut ClientSession,
        workspace: Workspace,
        lease: &'a ActiveOpLease,
        now: &'a str,
    ) -> BoxFuture<'a, Result<Workspace, ApplyError>>;
}

/// The Workspace after this transaction and, under a Paused Sandbox, what still has to be settled.
pub struct PreparedWorkspaceRemoval {
    pub workspace: Workspace,
    pub paused: Option<Box<PausedWorkspaceRemoval>>,
}

impl PreparedWorkspaceRemoval {
    // formal: no decision — Return the Workspace with nothing left to settle.
    fn complete(workspace: Workspace) -> Self {
        Self {
            workspace,
            paused: None,
        }
    }
}

/// The locked records of a removal under a Paused Sandbox.
pub struct PausedWorkspaceRemoval {
    pub lease: ActiveOpLease,
    pub parent: Sandbox,
    pub parent_fence: u64,
    pub children: RemovalChildren,
}

// formal: core — Qualify one removal, lock its records and write what this transaction can settle. | MongoDB session, Sandbox and Workspace aggregates, BSON | The Sandbox aggregate names its pause fence, its operation and its pending archive, and the Workspace aggregate accepts the numbered lease. Also decided by workspace_removal_preparation::rules::use_claimed_removal_reader, workspace_removal_preparation::rules::removal_is_left_to_the_runtime, workspace_removal_preparation::rules::parent_accepts_removal, workspace_removal_preparation::rules::removal_keeps_its_children, workspace_removal_preparation::rules::retired_parent_is_closed, workspace_removal_preparation::rules::removal_route, workspace_removal_preparation::rules::admitted_removal_waits. | workspace_removal_preparation::rules::removal_request
pub async fn prepare_removal<P: RemovalPort>(
    store: &CoreStore,
    session: &mut ClientSession,
    port: &P,
    id: &WorkspaceId,
    owner: &SubjectId,
    now: &str,
    claimed: Option<&Workspace>,
) -> Result<PreparedWorkspaceRemoval, ApplyError> {
    let document = store
        .workspace_rows()
        .find_one(doc! { "_id": id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let mut workspace = read_workspace(&document).map_err(ApplyError::Domain)?;
    let request = removal_request(
        workspace.owner.as_str(),
        owner.as_str(),
        workspace.status,
        claimed.map(|claim| workspace_matches(Some(&workspace), claim)),
    );
    match request {
        RemovalRequest::Unknown => return Err(ApplyError::Domain(SandboxStoreError::NotFound)),
        RemovalRequest::Superseded => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        RemovalRequest::Removed => return Ok(PreparedWorkspaceRemoval::complete(workspace)),
        RemovalRequest::Continues | RemovalRequest::Starts => {}
    }
    let parent_row = store
        .sandboxes()
        .find_one(doc! { "_id": workspace.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if removal_is_left_to_the_runtime(
        request,
        parent_row
            .as_ref()
            .and_then(|row| row.get_str("status").ok()),
    ) {
        return Ok(PreparedWorkspaceRemoval::complete(workspace));
    }
    let parent_row = parent_row.ok_or(ApplyError::Domain(SandboxStoreError::SandboxNotReady))?;
    let parent = P::read_sandbox(&parent_row).map_err(ApplyError::Domain)?;
    let held = RemovalParent {
        owner: parent.owner.as_str(),
        status: parent.status,
        capture: parent
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .map(|capture| capture.capture_id.as_str()),
    };
    if !parent_accepts_removal(held, owner.as_str()) {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }

    let children = if use_claimed_removal_reader(&claimed) {
        port.claimed_children(&workspace, session).await?
    } else {
        port.children(&workspace, session).await?
    };
    if !removal_keeps_its_children(
        request,
        children.matches_admitted(document.get_document("workspace_removal_victims").ok()),
    ) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let children_final = children.is_terminal();
    let rest = RetiredParent {
        retired_at: parent.retired_at.as_deref(),
        runtime: parent
            .runtime
            .as_ref()
            .map(|runtime| runtime.runtime_id.as_str()),
        operation: parent.in_flight_operation().map(|lease| lease.op_fence),
        reserved: parent
            .lifecycle
            .runtime_provision
            .as_ref()
            .map(|reservation| reservation.generation),
        archive_pending: parent.retirement_archive_pending(),
        valid: parent.validate().is_ok(),
    };
    if !retired_parent_is_closed(parent.status, children_final, rest) {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }
    let route = removal_route(
        request,
        parent.status,
        parent.workspace_offline_pause_fence(),
        children.can_settle_offline(),
    );
    match route {
        RemovalRoute::Waits => return Ok(PreparedWorkspaceRemoval::complete(workspace)),
        RemovalRoute::Paused => {
            return Err(ApplyError::Domain(
                SandboxStoreError::WorkspaceRemovalSandboxPaused,
            ))
        }
        RemovalRoute::Runtime | RemovalRoute::Retired | RemovalRoute::Offline(_) => {}
    }
    let previous: Option<ActiveOpLease> = document
        .get("op_lease")
        .filter(|lease| !matches!(lease, Bson::Null))
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if admitted_removal_waits(
        request,
        route,
        children_final,
        previous.as_ref().map(|lease| lease.phase),
    ) {
        return Ok(PreparedWorkspaceRemoval::complete(workspace));
    }
    match route {
        RemovalRoute::Retired | RemovalRoute::Offline(_) => {
            lock_offline_removal_records::<P>(store, &workspace, &parent, route, &children, session)
                .await?
        }
        _ => {
            port.lock_parent(workspace.sandbox_id.as_str(), session)
                .await?
        }
    }
    lock_workspace(store, &workspace, claimed, session).await?;
    let lease = if matches!(request, RemovalRequest::Continues) {
        previous.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?
    } else {
        port.stage_removal(
            session,
            &mut workspace,
            &document,
            previous.as_ref(),
            &children,
            now,
        )
        .await?
    };
    if !workspace.has_valid_removal_lease(&lease) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    match route {
        RemovalRoute::Offline(parent_fence) => Ok(PreparedWorkspaceRemoval {
            workspace,
            paused: Some(Box::new(PausedWorkspaceRemoval {
                lease,
                parent,
                parent_fence,
                children,
            })),
        }),
        RemovalRoute::Retired => port
            .settle_removal(session, workspace, &lease, now)
            .await
            .map(PreparedWorkspaceRemoval::complete),
        _ => Ok(PreparedWorkspaceRemoval::complete(workspace)),
    }
}

// formal: core — Lock the Workspace at its observed revision and, for a worker, under its claim. | MongoDB driver session | Raise the lock fence and accept exactly one match. work_claim_authority::workspace_claim renders the claim. | worktrees::rules::cas_matched_one
async fn lock_workspace(
    store: &CoreStore,
    workspace: &Workspace,
    claim: Option<&Workspace>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let mut filter = workspace_removal_filter(workspace)?;
    if let Some(claimed) = claim {
        let custody = workspace_claim(claimed).map_err(ApplyError::Domain)?;
        filter = doc! {"$and": [filter, custody]};
    }
    let locked = store
        .workspace_rows()
        .update_one(
            query(filter),
            doc! { "$inc": { "removal_lock_fence": 1_i64 } },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if cas_matched_one(locked.matched_count) {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: core — Select the Workspace exactly as it was read, without a cleanup. | BSON Document | Write each proved term with its observed value. Also decided by cma_kit_mongo::integer::signed_value. | workspace_removal_preparation::rules::removal_lock_terms
pub fn workspace_removal_filter(workspace: &Workspace) -> Result<Document, ApplyError> {
    let revision = signed(workspace.revision, "workspace removal revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mut filter = Document::new();
    for term in removal_lock_terms() {
        match term {
            RemovalLockTerm::Id => filter.insert("_id", workspace.id.as_str()),
            RemovalLockTerm::Sandbox => filter.insert("sandbox_id", workspace.sandbox_id.as_str()),
            RemovalLockTerm::Owner => filter.insert("owner", workspace.owner.as_str()),
            RemovalLockTerm::Version => {
                filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION)
            }
            RemovalLockTerm::Absent(field) => filter.insert(field, doc! { "$exists": false }),
            RemovalLockTerm::Revision => filter.insert("revision", revision),
        };
    }
    Ok(filter)
}

// formal: core — Select the observed Sandbox. A Paused one must also be free of a cleanup and of a native retirement. | BSON Document | Render the ID, owner, status and signed revision. Also decided by cma_kit_mongo::integer::signed_value. | workspace_removal_preparation::rules::parent_has_offline_gates
pub fn offline_parent_filter(
    parent: &Sandbox,
    route: RemovalRoute,
    retirement_action: &str,
) -> Result<Document, ApplyError> {
    let mut parent_filter = doc! {
        "_id": parent.id.as_str(), "owner": parent.owner.as_str(), "status": parent.status.name(),
        "revision": signed(parent.revision, "offline removal parent revision")
            .map_err(|detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail)))?,
        "ledger_maintenance": {"$exists": false},
    };
    if parent_has_offline_gates(route) {
        parent_filter.insert("channel_reuse_cleanup_execution", doc! {"$exists": false});
        parent_filter.insert(retirement_action, doc! {"$exists": false});
    }
    Ok(parent_filter)
}

// formal: core — Lock the Sandbox, then every child, at the observed revision. | MongoDB driver session | Stop at the first record whose guarded update did not match exactly one row. | worktrees::rules::cas_matched_one
async fn lock_offline_removal_records<P: RemovalPort>(
    store: &CoreStore,
    workspace: &Workspace,
    parent: &Sandbox,
    route: RemovalRoute,
    children: &RemovalChildren,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let parent_filter = offline_parent_filter(parent, route, P::RETIREMENT_ACTION)?;
    lock_removal_record(&store.sandboxes(), parent_filter, session).await?;
    children
        .lock(&store.agents(), &store.worktree_rows(), workspace, session)
        .await
}

// formal: core — Lock one record and accept exactly one match. | MongoDB driver session | Raise the lock fence under the given filter. | worktrees::rules::cas_matched_one
async fn lock_removal_record(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let locked = collection
        .update_one(filter, doc! {"$inc": {"removal_lock_fence": 1_i64}})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if !cas_matched_one(locked.matched_count) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}
