//! Decisions over the admitted cold Create inputs.

use cma_runtime_wire::provider_finality::digest;
use cma_runtime_wire::wire::v4::{PublishedWorkspace, WorkspacePlan};
use cma_runtime_wire::{CommandReceipt, WorkspaceSource};
use cma_sandbox_contract::native_pool::NativePoolMember;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::SandboxStatus;

use crate::workspace::{same_ascii_case, valid_hex};
use crate::writer::numbered_expiry_first;

use super::driver::Confirmed;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_sandbox_rules_spec.rs");

/// Rule — Only the executing ProvisionSandbox lease enters cold Create.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_sandbox_executes_result(kind, phase, result)))]
pub fn provision_sandbox_executes(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox) && matches!(phase, OpExecPhase::Executing)
}

/// Original operation and parent coordinates required before binding Bootstrap.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProvisionBootstrapAuthority<'a> {
    pub status: SandboxStatus,
    pub parent_sandbox: &'a str,
    pub claimed_sandbox: &'a str,
    pub sandbox_resource: bool,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub write_fence: u64,
    pub credential_generation: Option<u64>,
}

/// Rule — Bootstrap requires the exact provisioning parent, the executing Sandbox claim, ordered positive fences and generation-one credential custody.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures provision_bootstrap_entry_result(authority, allowed)))]
pub fn provision_bootstrap_entry(authority: ProvisionBootstrapAuthority<'_>) -> bool {
    matches!(authority.status, SandboxStatus::Provisioning)
        && authority.parent_sandbox == authority.claimed_sandbox
        && authority.sandbox_resource
        && provision_sandbox_executes(authority.kind, authority.phase)
        && authority.origin_fence != 0
        && authority.origin_fence <= authority.write_fence
        && !authority.operation_id.is_empty()
        && authority.credential_generation == Some(1)
}

/// Credential source families on the admitted parent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProvisionCredentialSource {
    Managed,
    ManagedConnection,
    Provided,
    Binding,
}

/// Rule — Managed and connection-managed credentials use the issuer, while provided keys and bindings use admitted custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_uses_issuer_result(source, result)))]
pub fn provision_uses_issuer(source: ProvisionCredentialSource) -> bool {
    matches!(
        source,
        ProvisionCredentialSource::Managed | ProvisionCredentialSource::ManagedConnection
    )
}

/// Rule — The admitted clone depth takes precedence over the current worker configuration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_clone_depth_result(admitted, configured, result)))]
pub fn provision_clone_depth(admitted: Option<u32>, configured: u32) -> u32 {
    match admitted {
        Some(depth) => depth,
        None => configured,
    }
}

/// Rule — Only a ProvisionSandbox operation enters cold allocation rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_rollback_entry_result(kind, result)))]
pub fn provision_rollback_entry(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox)
}

/// One observation in a cold rollback sweep. Initial presence probes and
/// the later authority reads are separate observations of the store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionRollbackObservation<Detached, Guard> {
    Journal(bool),
    InitialDetached(bool),
    InitialGuard(bool),
    Placement(bool),
    Unsent(bool),
    Detached(Option<Detached>),
    Guard(Option<Guard>),
    Fenced(bool),
}

/// The immediate next effect authorized by the latest observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionRollbackAction<Detached, Guard> {
    ReadInitialDetached,
    ReadInitialGuard,
    ConfirmLocal,
    CheckPlacement,
    ConfirmUnsent,
    ReadDetached,
    ReadGuard,
    Finish(bool),
    FenceDetached(Detached),
    FenceGuard(Guard),
    FenceProvider,
    RecheckPlacement,
}

/// Rule — Advance only the next rollback effect and preserve the exact detached or guard authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_rollback_dispatch_result(observed, result)))]
pub fn provision_rollback_dispatch<Detached, Guard>(
    observed: ProvisionRollbackObservation<Detached, Guard>,
) -> ProvisionRollbackAction<Detached, Guard> {
    use ProvisionRollbackAction as Action;
    use ProvisionRollbackObservation as Observation;

    match observed {
        Observation::Journal(true)
        | Observation::InitialDetached(true)
        | Observation::InitialGuard(true) => Action::CheckPlacement,
        Observation::Journal(false) => Action::ReadInitialDetached,
        Observation::InitialDetached(false) => Action::ReadInitialGuard,
        Observation::InitialGuard(false) => Action::ConfirmLocal,
        Observation::Placement(false) => Action::Finish(false),
        Observation::Placement(true) => Action::ConfirmUnsent,
        Observation::Unsent(true) => Action::Finish(true),
        Observation::Unsent(false) => Action::ReadDetached,
        Observation::Detached(Some(detached)) => Action::FenceDetached(detached),
        Observation::Detached(None) => Action::ReadGuard,
        Observation::Guard(Some(guard)) => Action::FenceGuard(guard),
        Observation::Guard(None) => Action::FenceProvider,
        Observation::Fenced(true) => Action::RecheckPlacement,
        Observation::Fenced(false) => Action::Finish(false),
    }
}

/// The three Home policy layouts persisted at admission or readback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProvisionHomeMode {
    LegacySnapshot,
    NativeVctEmptyV1,
    NativeVctFullHomeV2,
}

/// The complete immutable request of one Home from admission or inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProvisionHomeRequest<'a> {
    pub sandbox: &'a str,
    pub volume: &'a str,
    pub mode: ProvisionHomeMode,
    pub storage_class: &'a str,
    pub capacity_gib: u32,
    pub template_name: &'a str,
    pub template_generation: &'a str,
    pub scope: Option<&'a str>,
}

/// Exact occurrence count of an admitted Home in a provider inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionHomeSelection {
    Missing,
    Unique(usize),
    Duplicate,
}

/// Rule — Select the sole inventory row with the original Sandbox and volume IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures provision_home_inventory_result(target, rows, selected)))]
pub fn provision_home_inventory(
    target: ProvisionHomeRequest<'_>,
    rows: &[ProvisionHomeRequest<'_>],
) -> ProvisionHomeSelection {
    let mut selected: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            selected is Some ==> selected->0 < index
                && provision_home_inventory_match(target, rows@, selected->0 as int),
            forall|i: int| 0 <= i < index && #[trigger] provision_home_inventory_match(target, rows@, i)
                ==> selected == Some(i as usize),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if target.sandbox == row.sandbox && target.volume == row.volume {
            if let Some(_first) = selected {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(provision_home_inventory_match(target, rows@, index as int));
                    assert(exists|i: int, j: int| i < j
                        && provision_home_inventory_match(target, rows@, i)
                        && provision_home_inventory_match(target, rows@, j)) by {
                        assert(_first < index);
                    };
                }
                return ProvisionHomeSelection::Duplicate;
            }
            selected = Some(index);
        }
        index += 1;
    }
    match selected {
        Some(index) => ProvisionHomeSelection::Unique(index),
        None => ProvisionHomeSelection::Missing,
    }
}

/// Check the exact identified Home, or handle absence or conflicting inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionHomeReadback {
    Missing,
    Conflict,
    Validate(usize),
}

/// Rule — Only a unique row with the full original request can supply a Home receipt for validation.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_home_readback_result(target, rows, action)))]
pub fn provision_home_readback(
    target: ProvisionHomeRequest<'_>,
    rows: &[ProvisionHomeRequest<'_>],
) -> ProvisionHomeReadback {
    let index = match provision_home_inventory(target, rows) {
        ProvisionHomeSelection::Missing => return ProvisionHomeReadback::Missing,
        ProvisionHomeSelection::Duplicate => return ProvisionHomeReadback::Conflict,
        ProvisionHomeSelection::Unique(index) => index,
    };
    let current = rows[index];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(provision_home_inventory_result(target, rows, ProvisionHomeSelection::Unique(index)));
        assert(provision_home_inventory_match(target, rows@, index as int));
    }
    let same_scope = match (target.scope, current.scope) {
        (None, None) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    };
    let same_mode = matches!(
        (target.mode, current.mode),
        (
            ProvisionHomeMode::LegacySnapshot,
            ProvisionHomeMode::LegacySnapshot
        ) | (
            ProvisionHomeMode::NativeVctEmptyV1,
            ProvisionHomeMode::NativeVctEmptyV1
        ) | (
            ProvisionHomeMode::NativeVctFullHomeV2,
            ProvisionHomeMode::NativeVctFullHomeV2
        )
    );
    if same_mode
        && target.storage_class == current.storage_class
        && target.capacity_gib == current.capacity_gib
        && target.template_name == current.template_name
        && target.template_generation == current.template_generation
        && same_scope
    {
        ProvisionHomeReadback::Validate(index)
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!provision_home_request_equal(target, rows@[index as int]));
            assert(exists|i: usize| #[trigger] provision_home_inventory_result(
                target, rows, ProvisionHomeSelection::Unique(i))
                && !provision_home_request_equal(target, rows@[i as int])) by {
                assert(provision_home_inventory_result(target, rows, ProvisionHomeSelection::Unique(index)));
            };
        }
        ProvisionHomeReadback::Conflict
    }
}

/// Immutable data needed to construct the final cold Create receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProvisionWorkspace<W, R> {
    pub workspace: W,
    pub roster: R,
}

/// The saved bootstrap inputs carried through credential acquisition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProvisionBootstrap<P, Q> {
    pub plan: Q,
    pub freshly_bound: Option<P>,
}

/// The most recent completed effect, carrying the values needed by the next one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionForwardObservation<P, W, R, Q, M, B, E> {
    Start(MajorOpKind, OpExecPhase),
    Admitted(Result<(P, W), E>),
    Roster(P, W, Result<R, E>),
    Plan(P, ProvisionWorkspace<W, R>, Result<Q, E>),
    Bound(P, ProvisionWorkspace<W, R>, Q, Result<Option<P>, E>),
    CredentialSource(
        P,
        ProvisionWorkspace<W, R>,
        ProvisionBootstrap<P, Q>,
        ProvisionCredentialSource,
    ),
    Credential(
        ProvisionWorkspace<W, R>,
        ProvisionBootstrap<P, Q>,
        Result<M, E>,
    ),
    Bootstrapped(ProvisionWorkspace<W, R>, Result<B, E>),
}

/// Perform only the selected effect, or return the exact completed result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionForwardAction<P, W, R, Q, M, B, E> {
    Admit,
    RefuseCustody,
    ReturnError(E),
    ReadRoster(P, W),
    BuildPlan(P, ProvisionWorkspace<W, R>),
    Bind(P, ProvisionWorkspace<W, R>, Q),
    ReadCredentialSource(P, ProvisionWorkspace<W, R>, ProvisionBootstrap<P, Q>),
    IssueManaged(P, ProvisionWorkspace<W, R>, ProvisionBootstrap<P, Q>),
    ReadProvided(P, ProvisionWorkspace<W, R>, ProvisionBootstrap<P, Q>),
    Bootstrap(ProvisionWorkspace<W, R>, ProvisionBootstrap<P, Q>, M),
    Finish(ProvisionWorkspace<W, R>, B),
}

/// Rule — Continue after each successful observation with the exact original values. Stop on the first error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_forward_action_result(observed, action)))]
pub fn provision_forward_action<P, W, R, Q, M, B, E>(
    observed: ProvisionForwardObservation<P, W, R, Q, M, B, E>,
) -> ProvisionForwardAction<P, W, R, Q, M, B, E> {
    use ProvisionForwardAction as Action;
    use ProvisionForwardObservation as Observation;

    match observed {
        Observation::Start(kind, phase) if provision_sandbox_executes(kind, phase) => Action::Admit,
        Observation::Start(_, _) => Action::RefuseCustody,
        Observation::Admitted(Err(error))
        | Observation::Roster(_, _, Err(error))
        | Observation::Plan(_, _, Err(error))
        | Observation::Bound(_, _, _, Err(error))
        | Observation::Credential(_, _, Err(error))
        | Observation::Bootstrapped(_, Err(error)) => Action::ReturnError(error),
        Observation::Admitted(Ok((parent, workspace))) => Action::ReadRoster(parent, workspace),
        Observation::Roster(parent, workspace, Ok(roster)) => {
            Action::BuildPlan(parent, ProvisionWorkspace { workspace, roster })
        }
        Observation::Plan(parent, workspace, Ok(plan)) => Action::Bind(parent, workspace, plan),
        Observation::Bound(parent, workspace, plan, Ok(freshly_bound)) => {
            Action::ReadCredentialSource(
                parent,
                workspace,
                ProvisionBootstrap {
                    plan,
                    freshly_bound,
                },
            )
        }
        Observation::CredentialSource(parent, workspace, bootstrap, source) => {
            if provision_uses_issuer(source) {
                Action::IssueManaged(parent, workspace, bootstrap)
            } else {
                Action::ReadProvided(parent, workspace, bootstrap)
            }
        }
        Observation::Credential(workspace, bootstrap, Ok(material)) => {
            Action::Bootstrap(workspace, bootstrap, material)
        }
        Observation::Bootstrapped(workspace, Ok(response)) => Action::Finish(workspace, response),
    }
}

/// Rule — The checkpoint must include a member with both the retained name and UID.
#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures provision_checkpoint_member_result(target, members, present)))]
pub fn provision_checkpoint_member(target: (&str, &str), members: &[NativePoolMember]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= members.len(),
            forall|i: int| 0 <= i < index ==> !#[trigger] provision_checkpoint_member_match(target, members@, i),
        decreases members.len() - index,
    ))]
    while index < members.len() {
        let member = &members[index];
        if member.name.as_str() == target.0 && member.uid.as_str() == target.1 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(provision_checkpoint_member_match(target, members@, index as int));
                assert(exists|i: int| #[trigger] provision_checkpoint_member_match(target, members@, i));
            }
            return true;
        }
        index += 1;
    }
    false
}

/// Result of writing the guarded journal marker. A refused write needs a plain marker check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionJournalWrite<E> {
    Applied,
    Refused,
    Unavailable(E),
}

/// Observations before the existing allocation and Home effects may run.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionAllocationObservation<R, E> {
    RuntimeBound(bool),
    Placement(Result<(), E>),
    Journal(Result<bool, E>, bool),
    Preview(Result<(R, bool), E>),
    JournalWrite(Option<R>, ProvisionJournalWrite<E>),
    PlainWrite(Option<R>, Result<(), E>),
}

/// The next allocation effect and the exact release preview, if one was read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionAllocationAction<R, E> {
    ReuseBound,
    CheckPlacement,
    ReadJournal,
    Preview,
    BeginJournal(Option<R>),
    ConfirmPlain(Option<R>),
    BindJournaled(Option<R>),
    BindPlain(Option<R>),
    Refuse(E),
}

/// Rule — Reuse a bound runtime, otherwise qualify placement and an original route before allocating. Preserve every failure and release preview.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_allocation_action_result(observed, action)))]
pub fn provision_allocation_action<R, E>(
    observed: ProvisionAllocationObservation<R, E>,
) -> ProvisionAllocationAction<R, E> {
    use ProvisionAllocationAction as Action;
    use ProvisionAllocationObservation as Observation;

    match observed {
        Observation::RuntimeBound(true) => Action::ReuseBound,
        Observation::RuntimeBound(false) => Action::CheckPlacement,
        Observation::Placement(Ok(())) => Action::ReadJournal,
        Observation::Journal(Ok(true), _) => Action::BeginJournal(None),
        Observation::Journal(Ok(false), true) => Action::ConfirmPlain(None),
        Observation::Journal(Ok(false), false) => Action::Preview,
        Observation::Preview(Ok((reservation, true))) => Action::BeginJournal(Some(reservation)),
        Observation::Preview(Ok((reservation, false))) => Action::ConfirmPlain(Some(reservation)),
        Observation::JournalWrite(reservation, ProvisionJournalWrite::Applied) => {
            Action::BindJournaled(reservation)
        }
        Observation::JournalWrite(reservation, ProvisionJournalWrite::Refused) => {
            Action::ConfirmPlain(reservation)
        }
        Observation::PlainWrite(reservation, Ok(())) => Action::BindPlain(reservation),
        Observation::Placement(Err(error))
        | Observation::Journal(Err(error), _)
        | Observation::Preview(Err(error))
        | Observation::JournalWrite(_, ProvisionJournalWrite::Unavailable(error))
        | Observation::PlainWrite(_, Err(error)) => Action::Refuse(error),
    }
}

/// Authority recorded by the guarded Home writer independently of compute dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomeGrant<A> {
    First,
    Observe,
    Accepted(A),
}

/// The only effect allowed by the current Home dispatch result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomeSend<P, A, E> {
    Finish(P),
    Observe(P),
    ReadAcknowledged(P, A),
    CustodyLost,
    Refuse(E),
}

/// Rule — Only the invocation holding a fresh Home grant can complete the planned POST. Replay uses the exact existing acknowledgement or observes only.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_home_send_result(preparation, grant, action)))]
pub fn provision_home_send<P, A, E>(
    preparation: P,
    grant: Result<Option<ProvisionHomeGrant<A>>, E>,
) -> ProvisionHomeSend<P, A, E> {
    match grant {
        Ok(Some(ProvisionHomeGrant::First)) => ProvisionHomeSend::Finish(preparation),
        Ok(Some(ProvisionHomeGrant::Observe)) => ProvisionHomeSend::Observe(preparation),
        Ok(Some(ProvisionHomeGrant::Accepted(ack))) => {
            ProvisionHomeSend::ReadAcknowledged(preparation, ack)
        }
        Ok(None) => ProvisionHomeSend::CustodyLost,
        Err(error) => ProvisionHomeSend::Refuse(error),
    }
}

/// Rule — Bootstrap uses only the original validated boot of the claimed generation.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures provision_runtime_boot_result(binding, generation, selected)))]
pub fn provision_runtime_boot(binding: Option<&RuntimeBinding>, generation: u64) -> Option<&str> {
    let binding = binding?;
    let boot = binding.boot_id.as_ref()?;
    if binding.provision_generation == Some(generation) && binding.valid_boot_id() {
        Some(boot.as_str())
    } else {
        None
    }
}

/// The next value produced by the cold pinned-roster read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionRosterObservation<C, R> {
    Pins(usize),
    Capabilities(C, bool),
    Revisions(C, R),
    Unavailable,
    Invalid,
}

/// The sole next action or returned roster after the current observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionRosterAction<C, R> {
    Empty,
    ReadCapabilities,
    ReadRevisions(C),
    Ready(C, R),
    Retry,
    Refuse,
}

/// Rule — Empty pins skip capability and Store reads. A pinned roster needs Conversation and returns its exact revisions. Only a Store outage retries.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_roster_result(observation, action)))]
pub fn provision_roster<C, R>(
    observation: ProvisionRosterObservation<C, R>,
) -> ProvisionRosterAction<C, R> {
    use ProvisionRosterAction as Action;
    use ProvisionRosterObservation as Observation;

    match observation {
        Observation::Pins(0) => Action::Empty,
        Observation::Pins(_) => Action::ReadCapabilities,
        Observation::Capabilities(capabilities, true) => Action::ReadRevisions(capabilities),
        Observation::Capabilities(_, false) | Observation::Invalid => Action::Refuse,
        Observation::Revisions(capabilities, revisions) => Action::Ready(capabilities, revisions),
        Observation::Unavailable => Action::Retry,
    }
}

/// Borrow the durable fields of a Home receipt alongside its native authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProvisionHomeReceipt<'a> {
    pub volume: &'a str,
    pub request_digest: &'a str,
    pub storage_reference: &'a str,
    pub storage_generation: &'a str,
}

/// Rule — Skip provider verification only when the observed complete Home receipt is the retained acknowledgement's own receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(verify => ensures provision_home_ack_result(observed, acknowledged, same_native_authority, verify)))]
pub fn provision_home_ack_requires_verify(
    observed: Option<ProvisionHomeReceipt<'_>>,
    acknowledged: ProvisionHomeReceipt<'_>,
    same_native_authority: bool,
) -> bool {
    match observed {
        Some(current) => {
            current.volume != acknowledged.volume
                || current.request_digest != acknowledged.request_digest
                || current.storage_reference != acknowledged.storage_reference
                || current.storage_generation != acknowledged.storage_generation
                || !same_native_authority
        }
        None => true,
    }
}

/// The immutable Bootstrap request and its current authority fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProvisionBootstrapPlan<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub workspace: &'a WorkspacePlan,
    pub path: &'a str,
    pub command_count: usize,
}

/// The exact observations in one Bootstrap response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProvisionBootstrapReadback<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub workspace: &'a PublishedWorkspace,
    pub commands: &'a [CommandReceipt],
}

/// The two original Bootstrap receipt refusals, in their original order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionBootstrapRefusal {
    Wire,
    Startup,
}

/// Rule — Confirm exact authority, workspace and ordered command evidence before enforcing the admitted private snapshot pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_bootstrap_receipt_result(plan, readback, result)))]
pub fn provision_bootstrap_receipt(
    plan: ProvisionBootstrapPlan<'_>,
    readback: ProvisionBootstrapReadback<'_>,
) -> Result<(), ProvisionBootstrapRefusal> {
    let planned = plan.workspace;
    let actual = readback.workspace;
    let name = planned.name.as_str().as_bytes();
    let source_commit = match &actual.source_commit {
        Some(commit) => Some(commit.as_str()),
        None => None,
    };
    let source_allowed = match (&planned.source, source_commit) {
        (WorkspaceSource::PublicRepositorySnapshot { commit, .. }, Some(value)) => {
            value == commit.as_str()
        }
        (WorkspaceSource::RepositorySnapshot { .. }, Some(_)) => true,
        (WorkspaceSource::Init | WorkspaceSource::Clone { .. }, None) => true,
        _ => false,
    };
    let commits = [Some(actual.resolved_commit.as_str()), source_commit];
    let canonical_commits = commits.as_slice().iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == provision_optional_commit(*commit)))]
        |commit| match commit {
            Some(text) => {
                let bytes = text.as_bytes();
                (bytes.len() == 40 || bytes.len() == 64)
                    && bytes.iter().all(
                        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == provision_commit_byte(*byte)))]
                        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
                    )
            }
            None => true,
        },
    );
    if readback.fence != plan.fence
        || readback.operation != plan.operation
        || actual.workspace_id.as_str() != planned.workspace_id.as_str()
        || actual.name.as_str() != planned.name.as_str()
        || name.is_empty()
        || name.len() > 64
        || name[0] == b'.'
        || !name.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == provision_workspace_name_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'.' | b'_' | b'-'),
        )
        || actual.path.as_str() != plan.path
        || !canonical_commits
        || !source_allowed
        || readback.commands.len() != plan.command_count
    {
        return Err(ProvisionBootstrapRefusal::Wire);
    }
    let commands = readback.commands;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= commands.len(), commands@ == readback.commands@,
            commands.len() == plan.command_count, provision_bootstrap_envelope(plan, readback),
            forall|at: int| 0 <= at < index ==> provision_bootstrap_command(#[trigger] commands@[at], at),
        decreases commands.len() - index,
    ))]
    while index < commands.len() {
        let command = &commands[index];
        if command.index as usize != index
            || command.exit_code != 0
            || !digest(command.stdout_sha256.as_str())
            || !digest(command.stderr_sha256.as_str())
        {
            return Err(ProvisionBootstrapRefusal::Wire);
        }
        index += 1;
    }

    if let (
        WorkspaceSource::RepositorySnapshot {
            reference: Some(reference),
            ..
        },
        Some(actual_commit),
    ) = (&planned.source, source_commit)
    {
        let pin = reference.as_str();
        if valid_hex(pin, true) && !same_ascii_case(actual_commit, pin) {
            return Err(ProvisionBootstrapRefusal::Startup);
        }
    }
    Ok(())
}

/// Results in the order the worker can qualify an initial runtime request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionBootstrapRequestObservation<'a, Target, Error> {
    Entry(ProvisionBootstrapAuthority<'a>),
    Boot(Option<&'a str>),
    Home(&'a str, Result<Target, Error>),
    Execution {
        target: Target,
        boot: &'a str,
        admitted: Option<(u64, u64, u32)>,
        planned_depth: u32,
    },
}

/// Next operation, exact accepted execution inputs, or refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionBootstrapRequestAction<'a, Target, Error> {
    ReadBoot,
    ReadHome(&'a str),
    ReadExecution(Target, &'a str),
    Build(Target, &'a str, u64, u64),
    InvalidAuthority,
    Refuse(Error),
}

/// Rule — Qualify the original claim and boot before the Home target, preserve the exact Home error, and require validated execution with the admitted clone depth.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_bootstrap_request_action_result(observed, action)))]
pub fn provision_bootstrap_request_action<Target, Error>(
    observed: ProvisionBootstrapRequestObservation<'_, Target, Error>,
) -> ProvisionBootstrapRequestAction<'_, Target, Error> {
    use ProvisionBootstrapRequestAction as Action;
    use ProvisionBootstrapRequestObservation as Observation;

    match observed {
        Observation::Entry(authority) if provision_bootstrap_entry(authority) => Action::ReadBoot,
        Observation::Boot(Some(boot)) => Action::ReadHome(boot),
        Observation::Home(boot, Ok(target)) => Action::ReadExecution(target, boot),
        Observation::Home(_, Err(error)) => Action::Refuse(error),
        Observation::Execution {
            target,
            boot,
            admitted: Some((command, total, depth)),
            planned_depth,
        } if depth == planned_depth => Action::Build(target, boot, command, total),
        _ => Action::InvalidAuthority,
    }
}

/// Original home evidence read after compute was fenced.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProvisionRollbackHome<Request> {
    pub request: Request,
    pub released: bool,
    pub native_claim: bool,
    pub receipt: bool,
}

/// Rule — Inspect only an unresolved dispatched Home with no detached authority. Preserve the exact request, including any historical missing scope.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures provision_rollback_home_result(detached, dispatched, home, selected)))]
pub fn provision_rollback_home<Request>(
    detached: bool,
    dispatched: bool,
    home: Option<ProvisionRollbackHome<Request>>,
) -> Option<Request> {
    match home {
        Some(home)
            if !detached && dispatched && !home.released && !home.native_claim && !home.receipt =>
        {
            Some(home.request)
        }
        _ => None,
    }
}

/// Outcome of the original progress write under the current fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionProgressWrite {
    Applied,
    StaleFence,
    Superseded,
    Unavailable,
}

/// Effect result exposed to the numbered Create driver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionProgressAction {
    Continue,
    LoseCustody,
    Retry,
}

/// Rule — Advance only after an applied progress write. A stale fence loses custody. A superseded or uncertain write retries.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_progress_write_result(write, action)))]
pub fn provision_progress_write(write: ProvisionProgressWrite) -> ProvisionProgressAction {
    match write {
        ProvisionProgressWrite::Applied => ProvisionProgressAction::Continue,
        ProvisionProgressWrite::StaleFence => ProvisionProgressAction::LoseCustody,
        ProvisionProgressWrite::Superseded | ProvisionProgressWrite::Unavailable => {
            ProvisionProgressAction::Retry
        }
    }
}

/// Rule — Progress never regresses the retained update timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures provision_progress_timestamp_result(retained, sampled, selected)))]
pub fn provision_progress_timestamp<'a>(retained: &'a str, sampled: &'a str) -> &'a str {
    if numbered_expiry_first(retained.as_bytes(), sampled.as_bytes()) {
        retained
    } else {
        sampled
    }
}

/// Ordered observations of the original Bootstrap credential material.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionCredentialObservation<'a> {
    Material {
        sandbox: (&'a str, &'a str),
        owner: (&'a str, &'a str),
        same_source: bool,
        generation: u64,
    },
    Source(bool),
    Connection(bool, bool),
    Expiry(Option<u64>, u64),
    Grant {
        expires: u64,
        now: u64,
        margin: u64,
        actual: &'a str,
        expected: Option<&'a str>,
    },
}

/// The next check, original refusal, or permission to deliver the credential.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionCredentialAction {
    ValidateSource,
    ValidateConnection,
    ReadExpiry,
    ReadGrant { expires: u64, now: u64 },
    Ready,
    Refuse,
    Expiring,
}

/// Rule — Qualify the original generation-one credential and connection. Managed delivery checks the original grant before the inclusive expiry margin.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_credential_result(observed, action)))]
pub fn provision_credential(
    observed: ProvisionCredentialObservation<'_>,
) -> ProvisionCredentialAction {
    use ProvisionCredentialAction as Action;
    use ProvisionCredentialObservation as Observation;

    match observed {
        Observation::Material {
            sandbox,
            owner,
            same_source,
            generation,
        } if sandbox.0 == sandbox.1 && owner.0 == owner.1 && same_source && generation == 1 => {
            Action::ValidateSource
        }
        Observation::Source(true) => Action::ValidateConnection,
        Observation::Connection(true, true) => Action::ReadExpiry,
        Observation::Connection(true, false) => Action::Ready,
        Observation::Expiry(Some(expires), now) => Action::ReadGrant { expires, now },
        Observation::Grant {
            expires,
            now,
            margin,
            actual,
            expected: Some(expected),
        } if actual == expected => {
            if expires <= now.saturating_add(margin) {
                Action::Expiring
            } else {
                Action::Ready
            }
        }
        _ => Action::Refuse,
    }
}

/// A Home rollback observation after selecting the original dispatched request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomeCaptureObservation<Storage, Inventory, Receipt, Error> {
    Storage(Option<Storage>),
    Scope(Storage, bool),
    Inventory(Result<(ProvisionHomeReadback, Inventory), Error>),
    Receipt(Result<Receipt, Error>),
    Expired(Result<bool, Error>),
}

/// The next scoped effect or the exact disposition of the original rollback Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomeCaptureAction<Storage, Inventory, Receipt, Error> {
    CheckScope(Storage),
    ReadInventory(Storage),
    Validate(usize, Inventory),
    ConfirmExpiry,
    Pending,
    Outstanding,
    Observed(Receipt),
    MissingStorage,
    Conflict,
    Refuse(Error),
}

/// Rule — Read only the original scope, qualify a unique row, and retain Home debt only after a successful expiry read for absent inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_home_capture_result(observed, action)))]
pub fn provision_home_capture<Storage, Inventory, Receipt, Error>(
    observed: ProvisionHomeCaptureObservation<Storage, Inventory, Receipt, Error>,
) -> ProvisionHomeCaptureAction<Storage, Inventory, Receipt, Error> {
    use ProvisionHomeCaptureAction as Action;
    use ProvisionHomeCaptureObservation as Observation;

    match observed {
        Observation::Storage(Some(storage)) => Action::CheckScope(storage),
        Observation::Storage(None) => Action::MissingStorage,
        Observation::Scope(storage, true) => Action::ReadInventory(storage),
        Observation::Scope(_, false)
        | Observation::Inventory(Ok((ProvisionHomeReadback::Conflict, _))) => Action::Conflict,
        Observation::Inventory(Ok((ProvisionHomeReadback::Missing, _))) => Action::ConfirmExpiry,
        Observation::Inventory(Ok((ProvisionHomeReadback::Validate(index), rows))) => {
            Action::Validate(index, rows)
        }
        Observation::Receipt(Ok(receipt)) => Action::Observed(receipt),
        Observation::Expired(Ok(true)) => Action::Outstanding,
        Observation::Expired(Ok(false)) => Action::Pending,
        Observation::Inventory(Err(error))
        | Observation::Receipt(Err(error))
        | Observation::Expired(Err(error)) => Action::Refuse(error),
    }
}

/// The worker's first observation of the optional Warm Pool v2 route.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProvisionWarmPoolEntry<Pool> {
    pub pool: Option<Pool>,
    pub canary: bool,
    pub attempt: u32,
    pub write_fence: u64,
    pub origin_fence: u64,
}

/// Choose whether to read existing v2 authority and retain the configured pool.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionWarmPoolAction<Pool> {
    OrdinaryHome,
    ReadOriginal(Pool),
    Fresh(Pool),
}

/// Rule — A canary never enters the v2 pool route. Retry after the first attempt or takeover reads original authority before selecting a pool.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_warm_pool_entry_result(entry, action)))]
pub fn provision_warm_pool_entry<Pool>(
    entry: ProvisionWarmPoolEntry<Pool>,
) -> ProvisionWarmPoolAction<Pool> {
    match entry.pool {
        Some(pool) if !entry.canary => {
            if entry.attempt > 1 || entry.write_fence > entry.origin_fence {
                ProvisionWarmPoolAction::ReadOriginal(pool)
            } else {
                ProvisionWarmPoolAction::Fresh(pool)
            }
        }
        _ => ProvisionWarmPoolAction::OrdinaryHome,
    }
}

/// The original execution settings and whether Home has already been reserved.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionExecutionAction<Execution> {
    Keep(Execution),
    Pin(Execution, bool),
}

/// Rule — Preserve admitted execution settings. A newly pinned setting is saved before progress only if Home has already been reserved.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_execution_entry_result(admitted, configured, has_home, action)))]
pub fn provision_execution_entry<Execution>(
    admitted: Option<Execution>,
    configured: Execution,
    has_home: bool,
) -> ProvisionExecutionAction<Execution> {
    match admitted {
        Some(original) => ProvisionExecutionAction::Keep(original),
        None => ProvisionExecutionAction::Pin(configured, has_home),
    }
}

/// Progress through preflight for the original Home request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomePrepareObservation<Home, Storage, Plan, Error> {
    Home(Option<Home>),
    BeforePlan(Home, Result<(), Error>),
    Storage(Home, Option<Storage>),
    Plan(Home, Storage, Result<Plan, Error>),
    BeforeGrant(Home, Storage, Plan, Result<(), Error>),
}

/// The next permitted read or the original preflight refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomePrepareAction<Home, Storage, Plan, Error> {
    CheckPlacement(Home),
    ReadStorage(Home),
    Plan(Home, Storage),
    RecheckPlacement(Home, Storage, Plan),
    RequestGrant(Home, Storage, Plan),
    MissingHomeOrStorage,
    Refuse(Error),
}

/// Rule — Resolve placement and storage before planning the original Home. Recheck placement before requesting a grant. Keep the first error and exact plan.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_home_prepare_result(observed, action)))]
pub fn provision_home_prepare<Home, Storage, Plan, Error>(
    observed: ProvisionHomePrepareObservation<Home, Storage, Plan, Error>,
) -> ProvisionHomePrepareAction<Home, Storage, Plan, Error> {
    use ProvisionHomePrepareAction as Action;
    use ProvisionHomePrepareObservation as Observation;

    match observed {
        Observation::Home(Some(home)) => Action::CheckPlacement(home),
        Observation::Home(None) => return Action::MissingHomeOrStorage,
        Observation::Storage(_, None) => return Action::MissingHomeOrStorage,
        Observation::BeforePlan(home, Ok(())) => Action::ReadStorage(home),
        Observation::Storage(home, Some(storage)) => Action::Plan(home, storage),
        Observation::Plan(home, storage, Ok(plan)) => Action::RecheckPlacement(home, storage, plan),
        Observation::BeforeGrant(home, storage, plan, Ok(())) => {
            Action::RequestGrant(home, storage, plan)
        }
        Observation::BeforePlan(_, Err(error)) => return Action::Refuse(error),
        Observation::Plan(_, _, Err(error)) => return Action::Refuse(error),
        Observation::BeforeGrant(_, _, _, Err(error)) => return Action::Refuse(error),
    }
}

/// What is known about v2 adoption before reserving ordinary Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionWarmPoolObservation<'a, Release, Home, Error> {
    Select(Option<&'a str>, bool, Option<Release>),
    ReleaseCurrent(bool),
    Adopt(Result<Option<Home>, Error>),
    OpenClaim(Result<bool, Error>),
}

/// The next effect allowed by the original pool, release or Claim observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionWarmPoolSelection<'a, Release, Home, Error> {
    Guarded(&'a str),
    CheckRelease(Release),
    RefreshRelease,
    Fresh,
    Save(Home),
    ReadOpenClaim,
    OrdinaryHome,
    Retry,
    Refuse(Error),
}

/// Rule — A retained guard keeps its pool. Fresh selection checks any required release. An unadopted Home can fall back only after ruling out an open Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_warm_pool_selection_result(observed, action)))]
pub fn provision_warm_pool_selection<Release, Home, Error>(
    observed: ProvisionWarmPoolObservation<'_, Release, Home, Error>,
) -> ProvisionWarmPoolSelection<'_, Release, Home, Error> {
    use ProvisionWarmPoolObservation as Observation;
    use ProvisionWarmPoolSelection as Action;
    match observed {
        Observation::Select(Some(pool), _, _) => Action::Guarded(pool),
        Observation::Select(None, true, Some(release)) => Action::CheckRelease(release),
        Observation::Select(None, _, _) | Observation::ReleaseCurrent(true) => Action::Fresh,
        Observation::ReleaseCurrent(false) => Action::RefreshRelease,
        Observation::Adopt(Ok(Some(home))) => Action::Save(home),
        Observation::Adopt(Ok(None)) => Action::ReadOpenClaim,
        Observation::OpenClaim(Ok(false)) => Action::OrdinaryHome,
        Observation::OpenClaim(Ok(true)) => Action::Retry,
        Observation::Adopt(Err(error)) | Observation::OpenClaim(Err(error)) => {
            Action::Refuse(error)
        }
    }
}

/// Original parent observations before selecting the Bootstrap runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionBootstrapParentObservation<Parent, Error> {
    Entry(MajorOpKind, OpExecPhase, Option<Parent>),
    Read(Result<Option<Parent>, Error>),
    Runtime(Parent, bool, bool),
}

/// Carry the exact fresh or reread parent until runtime qualification finishes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionBootstrapParentAction<Parent, Error> {
    ReadParent,
    ReadRuntime(Parent, bool),
    Run(Parent, bool),
    RuntimeMissing,
    LoseCustody,
    Refuse(Error),
}

/// Rule — An executing cold claim reuses its freshly bound parent or reads the parent once. A missing read loses custody and a missing runtime waits.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_bootstrap_parent_result(observed, action)))]
pub fn provision_bootstrap_parent<Parent, Error>(
    observed: ProvisionBootstrapParentObservation<Parent, Error>,
) -> ProvisionBootstrapParentAction<Parent, Error> {
    use ProvisionBootstrapParentAction as Action;
    use ProvisionBootstrapParentObservation as Observation;
    match observed {
        Observation::Entry(kind, phase, _) if !provision_sandbox_executes(kind, phase) => {
            Action::LoseCustody
        }
        Observation::Entry(_, _, Some(parent)) => Action::ReadRuntime(parent, true),
        Observation::Entry(_, _, None) => Action::ReadParent,
        Observation::Read(Ok(Some(parent))) => Action::ReadRuntime(parent, false),
        Observation::Read(Ok(None)) => Action::LoseCustody,
        Observation::Read(Err(error)) => Action::Refuse(error),
        Observation::Runtime(parent, fresh, true) => Action::Run(parent, fresh),
        Observation::Runtime(_, _, false) => Action::RuntimeMissing,
    }
}

/// Original observations during one receiver-qualified Bootstrap send.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionBootstrapSendObservation<'a, Handle, Response, StoreError, ProviderError> {
    Binding(bool, Option<&'a RuntimeBinding>),
    Handle(Result<Handle, ProviderError>),
    Reply(Result<Option<Result<Response, ProviderError>>, StoreError>),
    Receipt(Response, Result<(), ProviderError>),
}

/// The permitted next effect, exact refusal, or proved response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionBootstrapSendAction<'a, Handle, Response, StoreError, ProviderError> {
    Fresh(&'a RuntimeBinding),
    Adopt,
    ConfirmReceiver(Handle),
    ReceiverMissing,
    ReceiverError(StoreError),
    ValidateReceipt(Response),
    Complete(Response),
    BindingMissing,
    Refuse(ProviderError),
    SendRefused(ProviderError),
}

/// Rule — Use the just-bound runtime or adopt the retained one. Separate missing receiver and Store error, then accept only a validated Bootstrap response.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_bootstrap_send_result(observed, action)))]
pub fn provision_bootstrap_send<Handle, Response, StoreError, ProviderError>(
    observed: ProvisionBootstrapSendObservation<'_, Handle, Response, StoreError, ProviderError>,
) -> ProvisionBootstrapSendAction<'_, Handle, Response, StoreError, ProviderError> {
    use ProvisionBootstrapSendAction as Action;
    use ProvisionBootstrapSendObservation as Observation;
    match observed {
        Observation::Binding(true, Some(binding)) => Action::Fresh(binding),
        Observation::Binding(true, None) => Action::BindingMissing,
        Observation::Binding(false, _) => Action::Adopt,
        Observation::Handle(Ok(handle)) => Action::ConfirmReceiver(handle),
        Observation::Reply(Err(error)) => Action::ReceiverError(error),
        Observation::Reply(Ok(None)) => Action::ReceiverMissing,
        Observation::Reply(Ok(Some(Ok(response)))) => Action::ValidateReceipt(response),
        Observation::Receipt(response, Ok(())) => Action::Complete(response),
        Observation::Handle(Err(error)) => return Action::Refuse(error),
        Observation::Receipt(_, Err(error)) => return Action::Refuse(error),
        Observation::Reply(Ok(Some(Err(error)))) => Action::SendRefused(error),
    }
}

/// Original generation-one material or the exact issuance refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionIssuanceObservation<Issuer, Material, Error, CustodyError> {
    Issuer(Option<Issuer>),
    Managed(Result<Material, Error>),
    Supplied(Result<Option<Material>, CustodyError>),
}

/// The permitted issuer effect or the material and refusal returned to the driver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionIssuanceAction<Issuer, Material, Error> {
    Issue(Issuer),
    Ready(Material),
    Settle(Error),
    Retry,
    MissingIssuer,
}

/// Rule — A missing issuer refuses managed delivery. Carry the original material or settle the exact managed refusal. Missing or unavailable supplied custody retries.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_issuance_result(observed, action)))]
pub fn provision_issuance<Issuer, Material, Error, CustodyError>(
    observed: ProvisionIssuanceObservation<Issuer, Material, Error, CustodyError>,
) -> ProvisionIssuanceAction<Issuer, Material, Error> {
    use ProvisionIssuanceAction as Action;
    use ProvisionIssuanceObservation as Observation;
    match observed {
        Observation::Issuer(None) => Action::MissingIssuer,
        Observation::Issuer(Some(issuer)) => Action::Issue(issuer),
        Observation::Managed(Ok(material)) | Observation::Supplied(Ok(Some(material))) => {
            Action::Ready(material)
        }
        Observation::Managed(Err(error)) => Action::Settle(error),
        Observation::Supplied(Ok(None) | Err(_)) => Action::Retry,
    }
}

/// Observations for settling a returned credential issuance failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionIssuanceFailure<Error, Cause, StoreError> {
    Issuer(Error, bool),
    Ruling(Error, Result<Confirmed<Cause>, StoreError>),
    Classified(bool),
}

/// The only follow-up to an original issuance refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionIssuanceRefusal<Error> {
    ReadRuling(Error),
    Classify(Error),
    Fatal,
    Retry,
}

/// Rule — Only uncertain issuance reads the durable ruling. Applied or replayed rollback is fatal, otherwise keep the original refusal classification.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_issuance_refusal_result(observed, action)))]
pub fn provision_issuance_refusal<Error, Cause, StoreError>(
    observed: ProvisionIssuanceFailure<Error, Cause, StoreError>,
) -> ProvisionIssuanceRefusal<Error> {
    use ProvisionIssuanceFailure as Observation;
    use ProvisionIssuanceRefusal as Action;
    match observed {
        Observation::Issuer(error, true) => Action::ReadRuling(error),
        Observation::Ruling(_, Ok(Confirmed::Applied(_) | Confirmed::Replayed(_)))
        | Observation::Classified(false) => Action::Fatal,
        Observation::Issuer(error, false) | Observation::Ruling(error, _) => {
            Action::Classify(error)
        }
        Observation::Classified(true) => Action::Retry,
    }
}

/// Exact authority retained by the executing Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionRetainedWarmHome<Detached, Guard> {
    Detached(Detached),
    Guarded(Guard),
}

/// The next Home effect after reading the original warm pool route.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionWarmHomeRecovery<Detached, Guard> {
    SaveDetached(Detached),
    ReuseGuard(Guard),
    SelectFresh,
}

/// Rule — Persist the retained detached Home, otherwise reuse the exact guard or select fresh only after an absent read.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_retained_warm_home_result(observed, action)))]
pub fn provision_retained_warm_home<Detached, Guard, Error>(
    observed: Result<Option<ProvisionRetainedWarmHome<Detached, Guard>>, Error>,
) -> Result<ProvisionWarmHomeRecovery<Detached, Guard>, Error> {
    match observed {
        Err(error) => Err(error),
        Ok(None) => Ok(ProvisionWarmHomeRecovery::SelectFresh),
        Ok(Some(ProvisionRetainedWarmHome::Detached(authority))) => {
            Ok(ProvisionWarmHomeRecovery::SaveDetached(authority))
        }
        Ok(Some(ProvisionRetainedWarmHome::Guarded(pool))) => {
            Ok(ProvisionWarmHomeRecovery::ReuseGuard(pool))
        }
    }
}

/// The two observations needed to retry saving an observed native Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomeMerge<'a, Parent> {
    Order {
        observed_revision: u64,
        current_revision: u64,
        observed_activity: &'a str,
        current_activity: &'a str,
    },
    Preimage {
        current: Parent,
        unchanged: bool,
    },
}

/// Compare the normalized preimage before carrying the current parent forward.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionHomeMergeAction<Parent> {
    ComparePreimage,
    Retain(Parent),
    Refuse,
}

/// Rule — Only a nonregressing activity revision with an unchanged normalized parent can retain an observed Home.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_home_merge_result(observed, action)))]
pub fn provision_home_merge<Parent>(
    observed: ProvisionHomeMerge<'_, Parent>,
) -> ProvisionHomeMergeAction<Parent> {
    match observed {
        ProvisionHomeMerge::Order {
            observed_revision,
            current_revision,
            observed_activity,
            current_activity,
        } if current_revision >= observed_revision
            && !numbered_expiry_first(
                observed_activity.as_bytes(),
                current_activity.as_bytes(),
            ) =>
        {
            ProvisionHomeMergeAction::ComparePreimage
        }
        ProvisionHomeMerge::Preimage { current, unchanged } if unchanged => {
            ProvisionHomeMergeAction::Retain(current)
        }
        _ => ProvisionHomeMergeAction::Refuse,
    }
}

/// Observations before setting the optional native Home readiness timer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionHomeRecheck<Parent, Error> {
    Clock(Result<i64, Error>),
    Parent(i64, Result<Option<(Parent, bool, bool)>, Error>),
    Lease {
        now_ms: i64,
        ends: Option<(i64, i64)>,
    },
}

/// Effects permitted under the current parent and lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionHomeRecheckAction<Parent, Error> {
    ReadParent(i64),
    RefuseRead(Error),
    LoseCustody,
    Retry,
    ReadLease(Parent, i64),
    SetTimer(Option<u64>),
}

/// Rule — Read the current parent after the clock, reject a bound or changed Home before lease lookup, and cap readiness at the earlier lease or operation deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_home_recheck_result(observed, action)))]
pub fn provision_home_recheck<Parent, Error>(
    observed: ProvisionHomeRecheck<Parent, Error>,
) -> ProvisionHomeRecheckAction<Parent, Error> {
    use ProvisionHomeRecheck as Observation;
    use ProvisionHomeRecheckAction as Action;
    match observed {
        Observation::Clock(Ok(now_ms)) => Action::ReadParent(now_ms),
        Observation::Clock(Err(error)) | Observation::Parent(_, Err(error)) => {
            Action::RefuseRead(error)
        }
        Observation::Parent(_, Ok(None)) | Observation::Lease { ends: None, .. } => {
            Action::LoseCustody
        }
        Observation::Parent(now_ms, Ok(Some((parent, false, true)))) => {
            Action::ReadLease(parent, now_ms)
        }
        Observation::Parent(_, Ok(Some(_))) => Action::Retry,
        Observation::Lease {
            now_ms,
            ends: Some((lease_until, deadline)),
        } => {
            let earliest = if lease_until <= deadline {
                lease_until
            } else {
                deadline
            };
            let remaining = super::saturate_timestamp(i128::from(earliest) - i128::from(now_ms));
            Action::SetTimer(if remaining >= 0 {
                Some(remaining as u64)
            } else {
                None
            })
        }
    }
}

/// The exact release inputs already available before any compatibility reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProvisionReleaseSelection<'a, Release> {
    pub admitted: Option<(Release, &'a str, bool)>,
    pub configured: Option<Release>,
    pub configured_version: &'a str,
    pub explicit_image: Option<&'a str>,
    pub home_reservation: bool,
    pub has_lane_revisions: bool,
}

/// Retain the original release, verify it before Home reservation, or pin the legacy image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionReleaseAction<'a, Release> {
    Use(Option<Release>, &'a str),
    CheckCurrent(Release, &'a str),
    ReserveLegacy,
}

/// Rule — A qualified admitted release wins, then an explicit image. Home reservation checks only a configured release. Legacy provisioning reserves only for versioned lanes.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_release_selection_result(selection, action)))]
pub fn provision_release_selection<Release>(
    selection: ProvisionReleaseSelection<'_, Release>,
) -> ProvisionReleaseAction<'_, Release> {
    use ProvisionReleaseAction as Action;
    let explicit = matches!(selection.explicit_image, Some(image) if !image.is_empty());
    match selection.admitted {
        Some((release, _, true)) if explicit => {
            Action::Use(Some(release), selection.configured_version)
        }
        Some((release, agent, _)) if !explicit && !agent.is_empty() => {
            Action::Use(Some(release), agent)
        }
        _ if selection.explicit_image.is_some() => {
            Action::Use(selection.configured, selection.configured_version)
        }
        _ if selection.home_reservation => match selection.configured {
            Some(release) => Action::CheckCurrent(release, selection.configured_version),
            None => Action::Use(None, selection.configured_version),
        },
        _ if selection.has_lane_revisions => Action::ReserveLegacy,
        _ => Action::Use(selection.configured, selection.configured_version),
    }
}

/// Original provider classification and the observations that can qualify a native Home retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionNativeHomeRetry<Failure, Delay, Class> {
    Classified {
        failure: Failure,
        retryable: bool,
        claim_pending: bool,
    },
    Home {
        failure: Failure,
        unresolved_native: bool,
        claim_pending: bool,
        configured: Delay,
    },
    Class {
        class: Option<Class>,
        configured: Delay,
        one_second: Delay,
        configured_below_cap: bool,
    },
}

/// The permitted read or the exact base from which a retry is scheduled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionNativeHomeRetryAction<Failure, Delay, Class> {
    Return(Failure),
    ReadHome(Failure, bool),
    ReadClass,
    FromStart(Delay),
    FromObservation(Delay, Class),
}

/// Rule — Only an ordinary retry on unresolved native Home changes its wake. Only a pending Claim with a classified retry samples the observation clock and applies the one-second cap.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_native_home_retry_result(observed, action)))]
pub fn provision_native_home_retry<Failure, Delay, Class>(
    observed: ProvisionNativeHomeRetry<Failure, Delay, Class>,
) -> ProvisionNativeHomeRetryAction<Failure, Delay, Class> {
    use ProvisionNativeHomeRetry as Observation;
    use ProvisionNativeHomeRetryAction as Action;
    match observed {
        Observation::Classified {
            failure,
            retryable: true,
            claim_pending,
        } => Action::ReadHome(failure, claim_pending),
        Observation::Classified { failure, .. }
        | Observation::Home {
            failure,
            unresolved_native: false,
            ..
        } => Action::Return(failure),
        Observation::Home {
            unresolved_native: true,
            claim_pending: true,
            ..
        } => Action::ReadClass,
        Observation::Home { configured, .. }
        | Observation::Class {
            configured,
            class: None,
            ..
        } => Action::FromStart(configured),
        Observation::Class {
            class: Some(class),
            configured,
            one_second,
            configured_below_cap,
        } => Action::FromObservation(
            if configured_below_cap {
                configured
            } else {
                one_second
            },
            class,
        ),
    }
}
