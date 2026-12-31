//! Decide the bound installation and Workspace setup execution.

use crate::install_state_rules::InstallRequestView;

#[cfg(verus_keep_ghost)]
include!("install_replay_plan_spec.rs");

/// A retained installation operation ID fits in 256 UTF-8 bytes, contains a
/// non-whitespace scalar, and contains no Unicode control character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_operation_id_rule(operation, result)))]
pub fn install_operation_id_allowed(operation: &str) -> bool {
    if operation.as_bytes().len() > 256 {
        return false;
    }
    let mut nonblank = false;
    let mut control = false;
    let characters = operation.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        scalars =>
        invariant operation.spec_bytes().len() <= 256,
            install_id_scan(operation@,
            vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), nonblank, control),
        ensures operation.spec_bytes().len() <= 256,
            nonblank == install_id_nonblank(operation@, operation@.len() as int),
            control == install_id_control(operation@, operation@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len(),
    ))]
    for scalar in characters {
        nonblank |= !scalar.is_whitespace();
        // Unicode General Category Cc, used by Rust char::is_control.
        control |= matches!(scalar, '\u{0000}'..='\u{001f}' | '\u{007f}'..='\u{009f}');
    }
    nonblank && !control
}

/// Match the stored digest to the digest computed from the current execution fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_request_digest_rule(stored@, computed@, result)))]
pub fn install_request_digest_matches(stored: &[u8], computed: &[u8]) -> bool {
    crate::enforcement::exact_bytes(stored, computed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallBegin<R> {
    Claim,
    Replay(R),
}

/// An existing record always replays. Only absence permits an exclusive claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_begin_rule(retained, result)))]
pub fn install_begin<R>(retained: Option<R>) -> InstallBegin<R> {
    match retained {
        Some(record) => InstallBegin::Replay(record),
        None => InstallBegin::Claim,
    }
}

/// Check the complete retained execution request before interpreting its phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_install_replay_rule(phase, retained, requested, result)))]
pub fn ordinary_install_replay(
    phase: crate::admission::InstallPhase,
    retained: Option<InstallRequestView<'_>>,
    requested: InstallRequestView<'_>,
) -> crate::admission::InstallAction {
    let same = match retained {
        Some(retained) => crate::install_state_rules::install_request_matches(retained, requested),
        None => false,
    };
    crate::admission::install_dispatch(crate::admission::InstallEvent::Replay(phase, same))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallExecution<R, E> {
    Completed(R),
    Failed(E),
    Indeterminate,
}

/// Keep the exact completion or final failure. An uncertain execution records no failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_execution_rule(observed, result)))]
pub fn install_execution<R, E>(observed: Result<R, (E, bool)>) -> InstallExecution<R, E> {
    match observed {
        Ok(receipt) => InstallExecution::Completed(receipt),
        Err((error, false)) => InstallExecution::Failed(error),
        Err((_, true)) => InstallExecution::Indeterminate,
    }
}

/// Confirm that the setup target belongs to the exact staged operation and names a Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_checkout_scope_rule(operation@, parent, checkout@, name, result)))]
pub fn setup_checkout_scope(
    operation: &[u8],
    parent: Option<&[crate::filesystem_rules::PathPart<'_>]>,
    checkout: &[crate::filesystem_rules::PathPart<'_>],
    name: Option<&[u8]>,
) -> bool {
    use crate::enforcement::lower_hex;
    use crate::filesystem_rules::path_components_equal;
    if !lower_hex(operation, 64) {
        return false;
    }
    match (parent, name) {
        (Some(parent), Some(name)) => parent.len() == checkout.len()
            && path_components_equal(parent, 0, checkout, 0, parent.len())
            && crate::decisions::safe_component(name),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupResult {
    Completed,
    TerminalFailure,
    RetryableFailure,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SetupFinish<P> {
    WaitForExplicitJoin,
    CheckSiblingProcesses(P),
    RemoveActive,
}

/// Retain an explicit join on definite failure and use the observed process baseline after success.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_finish_rule(outcome, namespace, baseline, result)))]
pub fn setup_finish<P>(outcome: SetupResult, namespace: bool, baseline: Option<P>) -> SetupFinish<P> {
    match (outcome, namespace, baseline) {
        (SetupResult::TerminalFailure, _, _) => SetupFinish::WaitForExplicitJoin,
        (SetupResult::Completed, true, Some(baseline)) => SetupFinish::CheckSiblingProcesses(baseline),
        _ => SetupFinish::RemoveActive,
    }
}

/// A successful or definitively failed worker has final process state. Keep an uncertain failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_worker_finality_rule(observed, result)))]
pub fn setup_worker_finality<E>(observed: Result<(), (E, bool)>) -> Result<(), E> {
    match observed {
        Err((error, true)) => Err(error),
        _ => Ok(()),
    }
}

/// The Runtime can independently verify restarted setup finality only as the namespace init.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures detached_setup_join_rule(pid, result)))]
pub fn detached_setup_join(pid: u32) -> bool {
    pid == 1
}

/// An empty setup does not capture a process baseline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_snapshot_needed_rule(commands, result)))]
pub fn setup_snapshot_needed(commands: usize) -> bool {
    commands != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallHashField<'a> {
    Domain(&'a [u8]),
    Long(u64),
    Short(u32),
}

/// Lay out the retained installation header before its original ordered command frames.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_hash_header_rule(timeout, total, output, count, result)))]
pub fn install_hash_header(timeout: u64, total: u64, output: u32, count: usize) -> [InstallHashField<'static>; 5] {
    let framed_count = if count > u32::MAX as usize { u32::MAX } else { count as u32 };
    [
        InstallHashField::Domain(b"chrono.install.request.v2\0"),
        InstallHashField::Long(timeout),
        InstallHashField::Long(total),
        InstallHashField::Short(output),
        InstallHashField::Short(framed_count),
    ]
}

/// A setup is admitted only if there is no live owner in the locked registry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_registry_admission_rule(active, result)))]
pub fn setup_registry_admits<T>(active: Option<T>) -> bool {
    active.is_none()
}

/// Preserve the observed table, or use the supplied empty table and report the error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_process_snapshot_rule(observed, empty, result)))]
pub fn setup_process_snapshot<P, E>(observed: Result<P, E>, empty: P) -> (P, Option<E>) {
    match observed {
        Ok(processes) => (processes, None),
        Err(error) => (empty, Some(error)),
    }
}

/// Only the supported namespace checks may consume the original sibling and baseline inputs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_namespace_inputs_rule(supported, siblings, baseline, result)))]
pub fn setup_namespace_inputs<S, P>(supported: bool, siblings: S, baseline: P) -> Option<(S, P)> {
    if supported { Some((siblings, baseline)) } else { None }
}
