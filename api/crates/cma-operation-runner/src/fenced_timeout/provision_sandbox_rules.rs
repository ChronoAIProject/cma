//! Decisions over the admitted cold Create inputs.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_sandbox_rules_spec.rs");

/// Rule — Only the executing ProvisionSandbox lease enters cold Create.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_sandbox_executes_result(kind, phase, result)))]
pub fn provision_sandbox_executes(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox) && matches!(phase, OpExecPhase::Executing)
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
    target: (&str, &str),
    rows: &[(&str, &str)],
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
        let (sandbox, volume) = rows[index];
        if target.0 == sandbox && target.1 == volume {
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
