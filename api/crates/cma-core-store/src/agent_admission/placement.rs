//! Find the parents that take a new Agent, and write the rows that it starts with.
use layer2_core::{
    sandbox::{
        store::{AgentAdmission, AgentCreation, SandboxStoreError},
        AgentOrigin, Sandbox, SandboxReviveCause, Workspace,
    },
    trigger_domain::{Launch, LaunchInitiation},
};
use mongodb::{
    bson::{doc, Bson, Document, RawDocumentBuf},
    ClientSession,
};

use super::{
    classify_agent_insert, classify_aggregate_insert, classify_log_insert, input_evidence,
    ADMISSION_INPUT,
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_log_storage::legacy_append::PreparedAppend,
    sandbox_storage::agent_records::{agent_document, insert_startup_lease},
    workspace_admission::rules::{kind_of, name_is_free, workspace_limit_refusal, AdmissionKind},
    workspaces::read_workspace,
    worktrees::worktree_document,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    creation_cause, parent_refusal, profile_parent_ready, recorded_initiation, workspace_is_owned,
    OtherInitiation, ParentRefusal, ParentState,
};

const NO_WORKSPACE: ApplyError = ApplyError::Domain(SandboxStoreError::WorkspaceNotReady);
const NO_SANDBOX: ApplyError = ApplyError::Domain(SandboxStoreError::SandboxNotReady);

// formal: core — Name the origin of an Agent without its payload. | Layer 2 enum | List every origin, so that a new one does not compile until it has a kind. | workspace_admission::rules::kind_of
fn origin_kind(origin: &AgentOrigin) -> AdmissionKind {
    let (profile, trigger, lifecycle) = match origin {
        AgentOrigin::Manual => (false, false, false),
        AgentOrigin::WorkspaceProfile { .. } => (true, false, false),
        AgentOrigin::Trigger { .. } => (false, true, false),
        AgentOrigin::Lifecycle { .. } => (false, false, true),
    };
    kind_of(profile, trigger, lifecycle)
}

/// An accepted receipt may be replayed after its original worker claim has ended.
/// New work still requires the live initiation fence.
// formal: core — Replay before the fence only for the initiation that the launch recorded with its input. | Layer 2 launch | Layer 2 checks the admission against that initiation. | agent_admission::placement::rules::recorded_initiation
pub fn replays_before_fence(
    launch: Option<&Launch>,
    given: Option<&LaunchInitiation>,
    admission: &AgentAdmission,
) -> Result<bool, SandboxStoreError> {
    let recorded = launch.filter(|launch| launch.input_protocol.is_some());
    let own = recorded.and_then(|launch| launch.initiation.as_ref());
    let equal = <LaunchInitiation as PartialEq>::eq;
    match recorded_initiation(recorded.is_some(), own, given, equal) {
        Ok(None) => Ok(false),
        Ok(Some(own)) => own.require_agent_admission(admission).map(|()| true),
        Err(OtherInitiation) => Err(SandboxStoreError::Conflict),
    }
}

/// Fence the Workspace against its cleanup, then read both parents of the Agent.
// formal: core — Refuse a parent that is missing, foreign or not ready. | MongoDB driver and Layer 2 Sandbox | The fence and the owner of the Workspace come before the Sandbox is read. They name their own rules. | agent_admission::placement::rules::parent_refusal
pub async fn open_parents(
    store: &CoreStore,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    admission: &AgentAdmission,
    session: &mut ClientSession,
) -> Result<(Workspace, Sandbox), ApplyError> {
    let workspace = owned_workspace(store, admission, session).await?;
    let sandbox = store
        .sandboxes()
        .find_one(doc! { "_id": workspace.sandbox_id.as_str() })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(read_sandbox)
        .transpose()
        .map_err(ApplyError::Domain)?;
    let state = sandbox.as_ref().map(|sandbox| ParentState {
        owner: sandbox.owner.as_str(),
        workspace: workspace.status,
        bootstrap: admission.admits_bootstrap(&workspace, sandbox),
        accepts: sandbox.accepts_creation_admission(),
    });
    match parent_refusal(state, workspace.owner.as_str()) {
        Some(ParentRefusal::Workspace) => Err(NO_WORKSPACE),
        Some(ParentRefusal::Sandbox) => Err(NO_SANDBOX),
        None => sandbox
            .map(|sandbox| (workspace, sandbox))
            .ok_or(NO_SANDBOX),
    }
}

// formal: core — Read the Workspace of this owner behind its raised admission fence. | MongoDB driver | A Workspace in cleanup is not matched. The fence needs exactly one row. | agent_admission::placement::rules::workspace_is_owned
async fn owned_workspace(
    store: &CoreStore,
    admission: &AgentAdmission,
    session: &mut ClientSession,
) -> Result<Workspace, ApplyError> {
    let (rows, id) = (store.workspace_rows(), admission.workspace_id.as_str());
    let open = rows
        .update_one(
            doc! {"_id": id,
            "channel_reuse_cleanup_execution":{"$exists":false},
            "owned_workspace_cleanup_admission_v1":{"$exists":false}},
            doc! {"$inc":{"owned_workspace_admission_fence":1_i64}},
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if !exactly_one_match(open.matched_count) {
        return Err(NO_WORKSPACE);
    }
    let workspace = rows
        .find_one(doc! { "_id": id })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(read_workspace)
        .transpose()
        .map_err(ApplyError::Domain)?;
    let owner = workspace.as_ref().map(|stored| stored.owner.as_str());
    if !workspace_is_owned(owner, admission.owner.as_str()) {
        return Err(NO_WORKSPACE);
    }
    workspace.ok_or(NO_WORKSPACE)
}

// formal: core — Refuse an Agent of the Workspace Profile outside a running Sandbox. | Layer 2 origin | Every other origin may wait for a revival. | agent_admission::placement::rules::profile_parent_ready
pub fn require_profile_parent(
    origin: &AgentOrigin,
    sandbox: &Sandbox,
) -> Result<(), SandboxStoreError> {
    if profile_parent_ready(origin_kind(origin), sandbox.status) {
        Ok(())
    } else {
        Err(SandboxStoreError::SandboxNotReady)
    }
}

// formal: core — Refuse an Agent at the limit of its Workspace and report the counted ones. | Layer 2 store error | The count is the one of the caller's transaction. | workspace_admission::rules::workspace_limit_refusal
pub fn require_free_slot(live: u64, sandbox: &Sandbox) -> Result<(), SandboxStoreError> {
    let limit = sandbox.limits.max_agents_per_workspace;
    match workspace_limit_refusal(live, limit) {
        Some(live) => Err(SandboxStoreError::AgentLimitReached { limit, live }),
        None => Ok(()),
    }
}

// formal: core — Name why the Sandbox is woken for this Agent. | Layer 2 cause | Hand over both causes. | agent_admission::placement::rules::creation_cause
pub fn revive_cause(origin: &AgentOrigin) -> SandboxReviveCause {
    creation_cause(
        origin_kind(origin),
        SandboxReviveCause::TriggerLaunch,
        SandboxReviveCause::AgentCreation,
    )
}

// formal: core — Refuse an Agent whose log already has an entry. | MongoDB driver | One entry of this Agent holds its log. | workspace_admission::rules::name_is_free
pub async fn require_new_log(
    store: &CoreStore,
    agent_id: &str,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let entry = store
        .agent_log_rows()
        .find_one(doc! { "agent_id": agent_id })
        .projection(doc! { "_id": 1 })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if name_is_free(entry.map(|_| ())) {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::SequenceConflict))
    }
}

/// What the first rows of an Agent recorded for the rest of its admission.
#[derive(Debug)]
pub struct FirstRows {
    pub startup_fence: u64,
    /// The first input as it was requested.
    pub input: Bson,
}

/// Insert the Worktree, the Agent with its startup lease, and the first entry of its log.
// formal: blocked — Insert the three first rows in their order. | MongoDB driver and BSON | A failed insert is named by agent_admission::rules::insert_refusal after its target. | agent_admission_placement::a_new_agent_starts_with_three_rows
pub async fn insert_first_rows(
    store: &CoreStore,
    admission: &AgentAdmission,
    creation: &mut AgentCreation,
    integrity: PreparedAppend,
    session: &mut ClientSession,
) -> Result<FirstRows, ApplyError> {
    store
        .worktree_rows()
        .insert_one(worktree_document(&creation.worktree).map_err(ApplyError::Domain)?)
        .session(&mut *session)
        .await
        .map_err(classify_aggregate_insert)?;
    let mut agent = agent_document(&creation.agent).map_err(ApplyError::Domain)?;
    let lease = insert_startup_lease(&creation.agent, &mut agent).map_err(ApplyError::Domain)?;
    let startup_fence = lease.op_fence;
    creation.agent.hydrate_operation_lease(Some(lease));
    let input = input_evidence(admission).map_err(ApplyError::Domain)?;
    agent.insert(ADMISSION_INPUT, input.clone());
    agent.insert("agent_log_integrity_v1", integrity.integrity);
    store
        .agents()
        .insert_one(agent)
        .session(&mut *session)
        .await
        .map_err(classify_agent_insert)?;
    store
        .agent_log_rows()
        .clone_with_type::<RawDocumentBuf>()
        .insert_one(&integrity.documents[0])
        .session(session)
        .await
        .map_err(classify_log_insert)?;
    Ok(FirstRows {
        startup_fence,
        input,
    })
}
