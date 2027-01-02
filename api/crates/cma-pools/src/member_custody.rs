//! Which Sandbox owns a prepared member, and what the Create of that Sandbox may do with it.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_sandbox_domain::{
    lease::MajorOpKind,
    status::{SandboxStatus, WorkspaceStatus},
    workspace_bootstrap::is_create_lease_id,
    OpExecPhase,
};

use crate::WarmSandboxState;

#[cfg(verus_keep_ghost)]
include!("member_custody_spec.rs");

/// The runtime that a record names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct MemberRuntime<'a> {
    pub id: &'a str,
    pub generation: Option<u64>,
    pub version: &'a str,
    pub boot: Option<&'a str>,
}

/// The lifecycle operation and the person that a claimed member was given to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct MemberOwner<'a> {
    pub operation: &'a str,
    pub owner: &'a str,
}

/// The Sandbox that asks for its member. Only a lifecycle Create has an operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AskingSandbox<'a> {
    pub operation: Option<&'a str>,
    pub owner: &'a str,
    pub runtime: Option<MemberRuntime<'a>>,
}

/// The storage that a Home was given.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HomeStorage<'a> {
    pub reference: &'a str,
    pub generation: &'a str,
}

/// The volume, the storage and the retained native claim of a Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct MemberHome<'a> {
    pub volume: &'a str,
    pub storage: Option<HomeStorage<'a>>,
    pub claim: Option<&'a str>,
}

/// The stored record of a prepared Machine.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PreparedMachine<'a> {
    pub id: &'a str,
    pub state: WarmSandboxState,
    pub machine: bool,
    pub owner: Option<MemberOwner<'a>>,
    pub home: Option<MemberHome<'a>>,
}

/// The Sandbox that retains the Machine of one operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetainedMachine<'a> {
    pub id: &'a str,
    pub operation: &'a str,
    pub owner: &'a str,
    pub home: Option<MemberHome<'a>>,
}

/// The records that name one Agent of a prepared member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct MemberAgent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
}

/// What the credential of a Sandbox shows before its first key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FirstCredential {
    pub managed: bool,
    pub key_generation: u64,
    pub delivered: bool,
    pub current: bool,
    pub pending: bool,
    pub revoke_debt: bool,
    pub service_grants: bool,
    pub service_scope: bool,
}

/// What a failed Create may clean up.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimCleanup {
    /// The claim of its prepared member.
    Prepared,
    /// The claim of a pool, and only with the record of its detached Home.
    Detached,
    /// The operation still runs and does not roll back.
    Running,
    /// Another operation rolls back.
    Foreign,
}

/// The names of a Workspace, as one record holds them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct MemberWorkspace<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub name: &'a str,
    pub path: &'a str,
}

/// What a stored Workspace shows while it waits for its preparation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WaitingWorkspace<'a> {
    /// The place of the Workspace in its profile. Every other Workspace has none.
    pub profile_index: Option<u16>,
    pub same_profile: bool,
    pub empty_source: bool,
    pub same_execution: bool,
    pub status: WorkspaceStatus,
    pub leased: bool,
    pub commit: Option<&'a str>,
}

/// What the Sandbox shows while it adopts the Workspace of its member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AdoptingSandbox<'a> {
    pub id: &'a str,
    pub status: SandboxStatus,
    /// The kind, the phase and the ID of the operation that holds the Sandbox.
    pub operation: Option<(MajorOpKind, OpExecPhase, &'a str)>,
    pub credential_delivered: bool,
    pub capture: bool,
}

/// The Agent that a request asks for. Only a lifecycle request has an operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AgentRequest<'a> {
    pub operation: Option<&'a str>,
    pub owner: &'a str,
    pub bound: bool,
    pub same_content: bool,
    pub same_workspace_profile: bool,
    pub workspace: &'a str,
}

/// How the request for an Agent goes on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentAdoption {
    /// The member did not reserve an Agent for this request.
    NotReserved,
    SandboxNotReady,
    WorkspaceNotReady,
    Adopt,
}

/// Whether two optional texts are equal.
/// Rule — Two missing texts are equal. A missing text never equals a stored one.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_optional_text_rule(left, right, same)))]
pub fn same_optional_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// Whether a member and its Sandbox name one runtime.
/// Rule — Both records need a runtime, and its identity, generation, version and boot must be equal.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures same_member_runtime_rule(member, sandbox, same),
))]
pub fn same_member_runtime(
    member: Option<MemberRuntime<'_>>,
    sandbox: Option<MemberRuntime<'_>>,
) -> bool {
    let (Some(member), Some(sandbox)) = (member, sandbox) else {
        return false;
    };
    let same_generation = match (member.generation, sandbox.generation) {
        (Some(member), Some(sandbox)) => member == sandbox,
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    };
    member.id == sandbox.id
        && same_generation
        && member.version == sandbox.version
        && same_optional_text(member.boot, sandbox.boot)
}

/// Whether the claimed member belongs to this Sandbox.
/// Rule — The Sandbox must come from the operation that took the member, with the same owner, profile, runtime and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(belongs =>
    ensures member_belongs_rule(owned, member, sandbox, same_profile, same_home, belongs),
))]
pub fn member_belongs(
    owned: &MemberOwner<'_>,
    member: Option<MemberRuntime<'_>>,
    sandbox: &AskingSandbox<'_>,
    same_profile: bool,
    same_home: bool,
) -> bool {
    matches!(sandbox.operation, Some(operation) if operation == owned.operation)
        && sandbox.owner == owned.owner
        && same_profile
        && same_member_runtime(member, sandbox.runtime)
        && same_home
}

/// Whether the record of a prepared Machine proves where the Machine of this Sandbox comes from.
/// Rule — The claimed Machine and the Sandbox must share their identity, operation, owner and profile, and the volume, storage and native claim of their Home.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    ensures machine_origin_rule(member, sandbox, same_profile, same_claim_request, proved),
))]
pub fn machine_origin_proved(
    member: &PreparedMachine<'_>,
    sandbox: &RetainedMachine<'_>,
    same_profile: bool,
    same_claim_request: bool,
) -> bool {
    let Some(owned) = member.owner else {
        return false;
    };
    let (Some(original), Some(retained)) = (member.home, sandbox.home) else {
        return false;
    };
    let (Some(stored), Some(kept)) = (original.storage, retained.storage) else {
        return false;
    };
    let (Some(claimed), Some(held)) = (original.claim, retained.claim) else {
        return false;
    };
    member.id == sandbox.id
        && matches!(member.state, WarmSandboxState::Claimed)
        && member.machine
        && owned.owner == sandbox.owner
        && owned.operation == sandbox.operation
        && same_profile
        && original.volume == retained.volume
        && stored.reference == kept.reference
        && stored.generation == kept.generation
        && claimed == held
        && same_claim_request
}

/// Which claim a Create may clean up under its lease.
/// Rule — Only a Create that fences its rollback cleans up. A prepared Create cleans up its member, a cold Create its detached claim, and no other operation cleans up anything.
#[cfg_attr(verus_keep_ghost, verus_spec(cleanup => ensures claim_cleanup_rule(kind, phase, cleanup)))]
pub fn claim_cleanup(kind: MajorOpKind, phase: OpExecPhase) -> ClaimCleanup {
    if !matches!(phase, OpExecPhase::FencingRollback) {
        return ClaimCleanup::Running;
    }
    match kind {
        MajorOpKind::ClaimPreparedSandbox => ClaimCleanup::Prepared,
        MajorOpKind::ProvisionSandbox => ClaimCleanup::Detached,
        MajorOpKind::CreateWorkspace
        | MajorOpKind::RemoveWorkspace
        | MajorOpKind::StartAgent
        | MajorOpKind::Turn
        | MajorOpKind::StopAgent
        | MajorOpKind::RestartAgent
        | MajorOpKind::DeleteAgent
        | MajorOpKind::PauseSandbox
        | MajorOpKind::ReviveSandbox
        | MajorOpKind::UpdateSandboxImage
        | MajorOpKind::RetireSandbox => ClaimCleanup::Foreign,
    }
}

/// Whether the stored Agent is the one that the member reserved.
/// Rule — The Agent needs the Sandbox, owner, Workspace, Worktree and profile of the reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(reserved =>
    ensures reserved_agent_rule(agent, member, same_profile, reserved),
))]
pub fn reserved_agent(
    agent: &MemberAgent<'_>,
    member: &MemberAgent<'_>,
    same_profile: bool,
) -> bool {
    agent.sandbox == member.sandbox
        && agent.owner == member.owner
        && agent.workspace == member.workspace
        && agent.worktree == member.worktree
        && same_profile
}

/// Whether the install of a prepared member may count for this Create.
/// Rule — Only a prepared lifecycle Create that still runs, holds its native claim and never had a key may reuse the install.
#[cfg_attr(verus_keep_ghost, verus_spec(reusable =>
    ensures prepared_install_rule(status, operation, lifecycle, credential, claim_held, reusable),
))]
pub fn prepared_install_reusable(
    status: SandboxStatus,
    operation: Option<(MajorOpKind, OpExecPhase)>,
    lifecycle: bool,
    credential: &FirstCredential,
    claim_held: bool,
) -> bool {
    matches!(status, SandboxStatus::Provisioning)
        && matches!(
            operation,
            Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing))
        )
        && lifecycle
        && credential.managed
        && credential.key_generation == 0
        && !credential.delivered
        && !credential.current
        && !credential.pending
        && !credential.revoke_debt
        && !credential.service_grants
        && !credential.service_scope
        && claim_held
}

/// Whether the prepared Workspace may count as the preparation of the stored one.
/// Rule — The member must belong to the Sandbox. The stored Workspace must be the reserved one, the first of its profile, with its owner, Sandbox, profile, name, path, execution and no other commit, and it must still wait under a lease. The Sandbox must have its credential and run the prepared Create with its own ID, without a capture.
#[cfg_attr(verus_keep_ghost, verus_spec(counts =>
    ensures prepared_workspace_rule(belongs, stored, reserved, workspace, commit, sandbox, counts),
))]
pub fn prepared_workspace_counts(
    belongs: bool,
    stored: &MemberWorkspace<'_>,
    reserved: &MemberWorkspace<'_>,
    workspace: &WaitingWorkspace<'_>,
    commit: &str,
    sandbox: &AdoptingSandbox<'_>,
) -> bool {
    let same_commit = match workspace.commit {
        None => true,
        Some(stored) => stored == commit,
    };
    let own_create = match sandbox.operation {
        Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing, operation)) => {
            is_create_lease_id(operation.as_bytes(), sandbox.id.as_bytes())
        }
        _ => false,
    };
    belongs
        && stored.id == reserved.id
        && stored.owner == reserved.owner
        && stored.sandbox == reserved.sandbox
        && stored.name == reserved.name
        && stored.path == reserved.path
        && matches!(workspace.profile_index, Some(index) if index == 0)
        && workspace.same_profile
        && workspace.empty_source
        && workspace.same_execution
        && matches!(workspace.status, WorkspaceStatus::Preparing)
        && workspace.leased
        && same_commit
        && matches!(
            sandbox.status,
            SandboxStatus::Provisioning | SandboxStatus::Active
        )
        && own_create
        && sandbox.credential_delivered
        && !sandbox.capture
}

/// Whether a new Workspace asks for the one of a prepared member.
/// Rule — It must be the first Workspace of the profile, in this Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(asks =>
    ensures first_workspace_rule(profile_index, candidate, sandbox, asks),
))]
pub fn asks_first_workspace(profile_index: Option<u16>, candidate: &str, sandbox: &str) -> bool {
    matches!(profile_index, Some(index) if index == 0) && candidate == sandbox
}

/// Whether the member reserved its Workspace for this request.
/// Rule — The profile and the owner must be those of the reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(reserved =>
    ensures reserved_workspace_rule(same_profile, candidate, owner, reserved),
))]
pub fn reserved_workspace(same_profile: bool, candidate: &str, owner: &str) -> bool {
    same_profile && candidate == owner
}

/// How the request for the reserved Agent goes on.
/// Rule — A request with another operation, owner, content or Workspace, or with a binding, does not mean the reserved Agent. Then the Sandbox must be active, and after that the Workspace must be ready at the prepared commit.
#[cfg_attr(verus_keep_ghost, verus_spec(adoption =>
    ensures agent_adoption_rule(owned, reserved, request, sandbox, workspace, commits, adoption),
))]
pub fn agent_adoption(
    owned: &MemberOwner<'_>,
    reserved: &str,
    request: &AgentRequest<'_>,
    sandbox: SandboxStatus,
    workspace: WorkspaceStatus,
    commits: (Option<&str>, Option<&str>),
) -> AgentAdoption {
    let meant = matches!(request.operation, Some(operation) if operation == owned.operation)
        && request.owner == owned.owner
        && !request.bound
        && request.same_content
        && request.same_workspace_profile
        && request.workspace == reserved;
    if !meant {
        AgentAdoption::NotReserved
    } else if !matches!(sandbox, SandboxStatus::Active) {
        AgentAdoption::SandboxNotReady
    } else if matches!(workspace, WorkspaceStatus::Ready)
        && same_optional_text(commits.0, commits.1)
    {
        AgentAdoption::Adopt
    } else {
        AgentAdoption::WorkspaceNotReady
    }
}

/// Whether the prepared install was made for the plan of this Sandbox.
/// Rule — Both the execution and the reached services must be those of the plan.
#[cfg_attr(verus_keep_ghost, verus_spec(planned =>
    ensures install_plan_rule(same_execution, same_reaches, planned),
))]
pub fn install_matches_plan(same_execution: bool, same_reaches: bool) -> bool {
    same_execution && same_reaches
}

/// Whether the receipt of a finished Create belongs to the operation that reports it.
/// Rule — The operation must be the prepared or the cold Create that the receipt is for, with the fence and the runtime operation of the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(belongs =>
    ensures create_receipt_rule(prepared, kind, fences, operations, belongs),
))]
pub fn create_receipt_belongs(
    prepared: bool,
    kind: MajorOpKind,
    fences: (u64, u64),
    operations: (&str, &str),
) -> bool {
    let same_kind = match kind {
        MajorOpKind::ClaimPreparedSandbox => prepared,
        MajorOpKind::ProvisionSandbox => !prepared,
        MajorOpKind::CreateWorkspace
        | MajorOpKind::RemoveWorkspace
        | MajorOpKind::StartAgent
        | MajorOpKind::Turn
        | MajorOpKind::StopAgent
        | MajorOpKind::RestartAgent
        | MajorOpKind::DeleteAgent
        | MajorOpKind::PauseSandbox
        | MajorOpKind::ReviveSandbox
        | MajorOpKind::UpdateSandboxImage
        | MajorOpKind::RetireSandbox => false,
    };
    same_kind && fences.0 == fences.1 && operations.0 == operations.1
}
