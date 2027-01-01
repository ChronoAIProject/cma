//! Admit one Agent in the caller's transaction: its gates, its parents, its rows and its first command.
//! Nothing here starts, commits or aborts that transaction.
use futures_util::future::BoxFuture;
use layer2_core::{
    admission::AdmissionCause,
    sandbox::{
        agent_io::AdmissionReceipt as CommandReceipt,
        store::{AgentAdmission, AgentCreation, SandboxStoreError},
        Agent, AgentCreationProvenance, AgentOrigin, Sandbox, SandboxEventKind, Workspace,
    },
    trigger_domain::{Launch, LaunchInitiation},
};
use mongodb::{bson::Document, ClientSession};
use std::ops::ControlFlow;

use super::{
    first_command::{self, rules::AdmissionPath, EvidenceRows, ReservationWork},
    next_workspace,
    parent::ChildParent,
    placement::{
        insert_first_rows, open_parents, replays_before_fence, require_free_slot, require_new_log,
        require_profile_parent, revive_cause,
    },
    records::{AdmissionReceipt, CreatedReceipt},
    reuse::{self, bound_receipt, AttachMessage, ReuseRequest, ReuseWork},
};
use crate::{
    agent_admission_errors::ApplyError,
    agent_admission_integrity::initial_integrity,
    agent_admission_parents::advance_workspace,
    agent_log_segments::{read_observation::ReadPort, transaction_scope::TransactionScope},
    credit_standing::{CheckParentCredit, CreditPreflight},
};

#[doc(hidden)]
pub mod rules;
use rules::{command_origin, gate_holds, keeps_message, lifecycle_claim, CommandOrigin};

type Answer<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// Ask the application about a request.
pub type AskRequest<A, T> =
    for<'a> fn(&'a A, &'a AgentAdmission, &'a mut ClientSession) -> Answer<'a, T>;

/// Ask the application about a request and the parents that will take its Agent.
pub type AskParents<A, T> = for<'a> fn(
    &'a A,
    &'a AgentAdmission,
    &'a Sandbox,
    &'a Workspace,
    &'a mut ClientSession,
) -> Answer<'a, T>;

/// Keep the initiation of a Launch with its worker until the transaction ends.
pub type FenceInitiation<A> = for<'a> fn(
    &'a A,
    &'a AgentAdmission,
    &'a LaunchInitiation,
    &'a mut ClientSession,
) -> Answer<'a, ()>;

/// The claim of the lifecycle operation that sent a request.
#[derive(Clone, Copy, Debug)]
pub struct LifecycleClaim<'a> {
    pub owner: &'a str,
    pub operation: &'a str,
    pub token: &'a str,
}

/// Raise the claim of a lifecycle operation, and tell whether it still holds.
pub type SealClaim<A> =
    for<'a> fn(&'a A, LifecycleClaim<'a>, &'a mut ClientSession) -> Answer<'a, bool>;

/// Tell whether the publisher of a Launch may still start new work.
pub type FencePublisher<A> =
    for<'a> fn(&'a A, &'a Launch, &'a mut ClientSession) -> Answer<'a, bool>;

/// What the application answers before a new Agent may be admitted.
pub struct AdmissionGates<A> {
    pub admit_binding: AskRequest<A, ()>,
    /// Read the Launch that a Trigger names.
    pub read_launch: AskRequest<A, Option<Launch>>,
    /// Find what an earlier transaction admitted for the same request.
    pub replay: AskRequest<A, Option<AdmissionReceipt>>,
    pub fence_initiation: FenceInitiation<A>,
    pub seal_claim: SealClaim<A>,
    pub fence_publisher: FencePublisher<A>,
}

/// Refuse new work of this cause while the budget is closed.
pub type RequireBudget<A> =
    for<'a> fn(&'a A, AdmissionCause, &'a mut ClientSession) -> Answer<'a, ()>;

/// A new Agent, as the record of its creation names it.
#[derive(Clone, Copy)]
pub struct CreatedAgent<'a> {
    pub admission: &'a AgentAdmission,
    pub agent: &'a Agent,
    pub sandbox: &'a Sandbox,
    pub initiation: Option<&'a LaunchInitiation>,
}

/// Record who created an Agent.
pub type RecordProvenance<A> = for<'a> fn(
    &'a A,
    CreatedAgent<'a>,
    &'a mut ClientSession,
) -> Answer<'a, AgentCreationProvenance>;

/// The steps between the parents and the rows of a new Agent that the application supplies.
pub struct CreationSteps<A> {
    /// Judge the owner of the Sandbox before new work.
    pub check_credit: CheckParentCredit<A>,
    pub require_budget: RequireBudget<A>,
    /// Tell whether the revision of the profile is still published, and keep it so.
    pub profile_is_pinned: AskRequest<A, bool>,
    /// Refuse a profile that no Launch and no Workspace has frozen for this request.
    pub require_frozen_profile: AskParents<A, ()>,
    /// Count the Agents that fill the Workspace.
    pub count_agents: AskParents<A, u64>,
    /// Take the Agent that was prepared for this request.
    pub take_prepared: AskParents<A, Option<AgentCreation>>,
    pub record_provenance: RecordProvenance<A>,
}

/// What the creation of an Agent borrows from the application.
pub struct CreationWork<'c, A, P> {
    pub gates: AdmissionGates<A>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub reuse: ReuseWork<'c, A, P>,
    pub steps: CreationSteps<A>,
    /// It names the store and the core store of the whole creation.
    pub parent: ChildParent<'c, A>,
    pub reservation: ReservationWork<'c, A>,
}

/// Whether the owner of the Sandbox is judged for a new Agent.
#[derive(Clone, Copy)]
pub enum AdmissionCredit<'a> {
    Check(Option<&'a CreditPreflight>),
    /// The roster that the admitted creation of its Sandbox has pinned. That creation was judged already.
    PinnedCreate,
}

/// One request, and how its caller wants the Agent admitted.
#[derive(Clone, Copy)]
pub struct CreationRequest<'a> {
    pub admission: &'a AgentAdmission,
    /// Take over a live Agent with the same profile instead of a new one.
    pub reuse_existing: bool,
    /// The profile comes from the catalogue.
    pub catalogue: bool,
    pub initiation: Option<&'a LaunchInitiation>,
    pub lifecycle_token: Option<&'a str>,
    pub credit: AdmissionCredit<'a>,
}

/// A request that has passed its gates.
struct Opened {
    launch: Option<Launch>,
    path: AdmissionPath,
}

/// The parents as this transaction has read them.
struct Parents {
    workspace: Workspace,
    sandbox: Sandbox,
}

/// What the rows of a new Agent need from the application.
struct Writers<'c, A> {
    parent: ChildParent<'c, A>,
    record_provenance: RecordProvenance<A>,
    attach_message: AttachMessage<A>,
    reservation: ReservationWork<'c, A>,
    evidence: EvidenceRows<'c>,
}

const CONFLICT: ApplyError = ApplyError::Domain(SandboxStoreError::Conflict);

// formal: core — Admit one Agent for this request, or answer with the one that stands for it already. | Layer 2 admission, MongoDB driver and the application's steps | The gates come first, then the parents, the credit of their owner, the budget and the search for an Agent to take over. Only then is a new Agent planned and written. | agent_admission::placement::rules::profile_parent_ready
pub async fn create<A: Sync, P: ReadPort>(
    work: CreationWork<'_, A, P>,
    request: CreationRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<AdmissionReceipt, ApplyError> {
    let CreationWork {
        gates,
        read_sandbox,
        reuse,
        steps,
        parent,
        reservation,
    } = work;
    let (store, admission) = (parent.store, request.admission);
    let opened = match pass_gates(store, &gates, request, scope.session()).await? {
        ControlFlow::Break(replayed) => return Ok(replayed),
        ControlFlow::Continue(opened) => opened,
    };
    let (workspace, sandbox) =
        open_parents(parent.core, read_sandbox, admission, scope.session()).await?;
    check_credit(store, &steps, request.credit, &sandbox, scope.session()).await?;
    // Before the reuse too: it may revive a paused Sandbox, and a platform stop refuses that.
    (steps.require_budget)(store, admission.admission_cause(), scope.session()).await?;
    let (attach_message, evidence) = (reuse.attach_message, reuse.evidence);
    let taken = ReuseRequest {
        admission,
        workspace: &workspace,
        sandbox: &sandbox,
        requested: request.reuse_existing,
        launch: opened.launch.as_ref(),
    };
    if let Some(receipt) = Box::pin(reuse::reuse(reuse, taken, scope)).await? {
        return Ok(receipt);
    }
    require_profile_parent(&admission.origin, &sandbox).map_err(ApplyError::Domain)?;
    let parents = Parents { workspace, sandbox };
    let session = scope.session();
    let creation = plan_agent(store, &steps, request, opened.path, &parents, session).await?;
    let writers = Writers {
        parent,
        record_provenance: steps.record_provenance,
        attach_message,
        reservation,
        evidence,
    };
    let created = write_agent(writers, request, &opened, parents, creation, scope).await?;
    Ok(AdmissionReceipt::Created(Box::new(created)))
}

// formal: core — Answer a repeated request before any new work, and let only a request with its claims go on. | Layer 2 launch and the application's gates | The initiation is fenced after the first replay and before the second. A lost claim, a request without its owner and a lost publisher are refused in this order. Also decided by agent_admission::creation::rules::lifecycle_claim. | agent_admission::creation::rules::gate_holds
async fn pass_gates<A>(
    store: &A,
    gates: &AdmissionGates<A>,
    request: CreationRequest<'_>,
    session: &mut ClientSession,
) -> Result<ControlFlow<AdmissionReceipt, Opened>, ApplyError> {
    let CreationRequest {
        admission,
        initiation,
        lifecycle_token,
        ..
    } = request;
    (gates.admit_binding)(store, admission, session).await?;
    let launch = (gates.read_launch)(store, admission, session).await?;
    let early = replays_before_fence(launch.as_ref(), initiation, admission);
    if early.map_err(ApplyError::Domain)? {
        if let Some(replayed) = (gates.replay)(store, admission, session).await? {
            return Ok(ControlFlow::Break(replayed));
        }
    }
    if let Some(initiation) = initiation {
        (gates.fence_initiation)(store, admission, initiation, session).await?;
    }
    if let Some(replayed) = (gates.replay)(store, admission, session).await? {
        return Ok(ControlFlow::Break(replayed));
    }
    let claim = lifecycle_claim(lifecycle_token, lifecycle_operation(&admission.origin));
    let sealed = match claim.map_err(|_| CONFLICT)? {
        Some((operation, token)) => {
            let claim = LifecycleClaim {
                owner: admission.owner.as_str(),
                operation,
                token,
            };
            Some((gates.seal_claim)(store, claim, session).await?)
        }
        None => None,
    };
    if !gate_holds(sealed) {
        return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
            "Agent admission lost its lifecycle claim".into(),
        )));
    }
    // A retained admission is replayed above with its original execution identity.
    let path = AdmissionPath::classify(admission).map_err(ApplyError::Domain)?;
    let published = match &launch {
        Some(launch) => Some((gates.fence_publisher)(store, launch, session).await?),
        None => None,
    };
    if !gate_holds(published) {
        return Err(CONFLICT);
    }
    Ok(ControlFlow::Continue(Opened { launch, path }))
}

// formal: blocked — Judge the owner of the Sandbox for every new Agent but one of a pinned roster. | MongoDB driver and the standing port of the application | A request without a preflight is judged too. The standing decides in the application. | agent_creation::only_a_pinned_roster_is_admitted_without_a_credit_check
async fn check_credit<A>(
    store: &A,
    steps: &CreationSteps<A>,
    credit: AdmissionCredit<'_>,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let preflight = match credit {
        AdmissionCredit::Check(preflight) => preflight,
        AdmissionCredit::PinnedCreate => return Ok(()),
    };
    (steps.check_credit)(store, session, sandbox, preflight)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(ApplyError::Domain)
}

#[doc(hidden)]
// formal: blocked — Name the lifecycle operation that sent a request. | Layer 2 Agent origin | No choice here. Only a lifecycle origin has an operation. | agent_creation::only_a_lifecycle_request_brings_a_claim
pub fn lifecycle_operation(origin: &AgentOrigin) -> Option<&str> {
    match origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id),
        AgentOrigin::Manual
        | AgentOrigin::WorkspaceProfile { .. }
        | AgentOrigin::Trigger { .. } => None,
    }
}

// formal: core — Plan the new Agent below its parents, or take the one that was prepared for the request. | Layer 2 admission and the application's steps | A profile of the catalogue must be published or frozen before the free place is counted. Also decided by agent_admission::creation::rules::keeps_message. | agent_admission::creation::rules::gate_holds
async fn plan_agent<A>(
    store: &A,
    steps: &CreationSteps<A>,
    request: CreationRequest<'_>,
    path: AdmissionPath,
    parents: &Parents,
    session: &mut ClientSession,
) -> Result<AgentCreation, ApplyError> {
    let admission = request.admission;
    let Parents { workspace, sandbox } = parents;
    let pinned = if request.catalogue {
        Some((steps.profile_is_pinned)(store, admission, session).await?)
    } else {
        None
    };
    if !gate_holds(pinned) {
        (steps.require_frozen_profile)(store, admission, sandbox, workspace, session).await?;
    }
    let live = (steps.count_agents)(store, admission, sandbox, workspace, session).await?;
    require_free_slot(live, sandbox).map_err(ApplyError::Domain)?;
    let prepared = (steps.take_prepared)(store, admission, sandbox, workspace, session).await?;
    let mut creation = match prepared {
        Some(creation) => creation,
        None => admission
            .materialize_for_parent(workspace, sandbox)
            .map_err(ApplyError::Domain)?,
    };
    creation.validate_replay().map_err(ApplyError::Domain)?;
    if !keeps_message(path) {
        creation.agent.conversation.first_message = None;
    }
    Ok(creation)
}

// formal: core — Write a new Agent with its parents, its first rows, its first command and both events. | Layer 2 rows, MongoDB driver and the application's writers | The record of the creation comes first, the parents before the rows, the evidence of the first command before the events. | agent_admission::first_command::rules::path_attaches
async fn write_agent<A>(
    writers: Writers<'_, A>,
    request: CreationRequest<'_>,
    opened: &Opened,
    parents: Parents,
    mut creation: AgentCreation,
    scope: &mut TransactionScope<'_>,
) -> Result<CreatedReceipt, ApplyError> {
    let admission = request.admission;
    let Parents { workspace, sandbox } = parents;
    let parent = writers.parent;
    let (store, core) = (parent.store, parent.core);
    let created = CreatedAgent {
        admission,
        agent: &creation.agent,
        sandbox: &sandbox,
        initiation: request.initiation,
    };
    let provenance = (writers.record_provenance)(store, created, scope.session()).await?;
    require_new_log(core, creation.agent.id.as_str(), scope.session()).await?;
    let integrity = initial_integrity(&creation).map_err(ApplyError::Domain)?;
    let next_workspace = next_workspace(&workspace)?;
    advance_workspace(core, &workspace, &next_workspace, scope.session()).await?;
    let cause = revive_cause(&admission.origin);
    let (next_sandbox, revival_event) = parent
        .advance(admission, &sandbox, &workspace, cause, scope)
        .await?;
    let rows = insert_first_rows(core, admission, &mut creation, integrity, scope.session());
    let rows = rows.await?;
    let (agent, fence) = (&mut creation.agent, rows.startup_fence);
    if opened.path.attaches() {
        let launch = opened.launch.as_ref();
        let session = scope.session();
        (writers.attach_message)(store, launch, admission, agent, Some(fence), session).await?;
    }
    let startup_command = first_command(
        writers.reservation,
        opened.path,
        admission,
        agent,
        &next_sandbox,
        scope.session(),
    )
    .await?;
    let startup_hold = first_command::record(
        writers.evidence,
        agent,
        startup_command.as_ref(),
        rows.input,
        fence,
        scope.session(),
    )
    .await?;
    let (append_event, at) = (parent.append_event, &admission.event_at);
    let kind = SandboxEventKind::WorktreeCreated {
        workspace_id: workspace.id.clone(),
        worktree_id: creation.worktree.id.clone(),
    };
    let worktree_event =
        append_event(store, scope.session(), &sandbox.id, at.clone(), kind).await?;
    let kind = SandboxEventKind::AgentCreated {
        workspace_id: workspace.id,
        worktree_id: creation.worktree.id.clone(),
        agent_id: creation.agent.id.clone(),
    };
    let agent_event = append_event(store, scope.session(), &sandbox.id, at.clone(), kind).await?;
    Ok(CreatedReceipt {
        provenance,
        creation,
        startup_command,
        startup_hold,
        workspace: next_workspace,
        sandbox: next_sandbox,
        revival_event,
        worktree_event,
        agent_event,
    })
}

// formal: core — Give a new Agent the command of its first message. | Layer 2 first message and the application's reservations | A command that the message names is taken as it is. A message without a command is refused with the error of its path. | agent_admission::creation::rules::command_origin
async fn first_command<A>(
    reservation: ReservationWork<'_, A>,
    path: AdmissionPath,
    admission: &AgentAdmission,
    agent: &Agent,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<Option<CommandReceipt>, ApplyError> {
    let named = bound_receipt(agent);
    match command_origin(path, named.is_some()) {
        CommandOrigin::Nothing => Ok(None),
        CommandOrigin::Named => Ok(named),
        CommandOrigin::Reserved => {
            let reserved =
                first_command::reserve(reservation, admission, agent, sandbox, session).await?;
            Ok(Some(reserved))
        }
        CommandOrigin::Unattached => {
            Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "lifecycle first-message binding was not attached",
            )))
        }
        CommandOrigin::Conflict => Err(CONFLICT),
    }
}
