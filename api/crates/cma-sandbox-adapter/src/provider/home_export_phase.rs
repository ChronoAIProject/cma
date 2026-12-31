#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_export_phase_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportContainerStatus<'a> {
    pub name: &'a str,
    pub restart_count: i32,
    pub ready: bool,
    pub running: bool,
    pub exit_code: Option<i32>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportRoster<'a> {
    pub count: usize,
    pub first: Option<ExportContainerStatus<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportPodStatus<'a> {
    pub phase: Option<&'a str>,
    pub initial: ExportRoster<'a>,
    pub transfer: ExportRoster<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExportPhase {
    RemovalPending,
    Invalid,
    Pending,
    Exporting,
    Ready,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_export_phase_rule(deleting, observed, result)))]
pub fn home_export_phase(deleting: bool, observed: Option<ExportPodStatus<'_>>) -> ExportPhase {
    if deleting {
        return ExportPhase::RemovalPending;
    }
    let Some(observed) = observed else {
        return ExportPhase::Pending;
    };
    // Kubernetes v1.32.0 staging/src/k8s.io/api/core/v1/types.go defines PodFailed, PodSucceeded and PodUnknown.
    if observed.phase == Some("Failed")
        || observed.phase == Some("Succeeded")
        || observed.phase == Some("Unknown")
    {
        return ExportPhase::Failed;
    }
    if observed.initial.count > 1 || observed.transfer.count > 1 {
        return ExportPhase::Invalid;
    }
    let initial = observed.initial.first;
    let transfer = observed.transfer.first;
    if (observed.initial.count == 1) != initial.is_some()
        || (observed.transfer.count == 1) != transfer.is_some()
    {
        return ExportPhase::Invalid;
    }
    if matches!(initial, Some(entry) if entry.name != "export" || entry.restart_count != 0)
        || matches!(transfer, Some(entry) if entry.name != "transfer" || entry.restart_count != 0)
    {
        return ExportPhase::Invalid;
    }
    let exit = match initial {
        Some(entry) => entry.exit_code,
        None => None,
    };
    if matches!(exit, Some(code) if code != 0)
        || matches!(transfer, Some(entry) if entry.exit_code.is_some())
    {
        return ExportPhase::Failed;
    }
    if exit == Some(0) && matches!(transfer, Some(entry) if entry.ready && entry.running) {
        return ExportPhase::Ready;
    }
    if matches!(initial, Some(entry) if entry.running || entry.exit_code.is_some()) {
        ExportPhase::Exporting
    } else {
        ExportPhase::Pending
    }
}
