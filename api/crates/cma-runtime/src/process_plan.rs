//! Worktree identity, process claims and retained writer decisions for an Agent slot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("process_plan_spec.rs");

use crate::enforcement::exact_bytes;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SlotBranchMarker<'a> {
    pub prefix: &'static str,
    pub operation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures slot_branch_marker_rule(operation, marker)))]
pub fn slot_branch_marker(operation: &str) -> SlotBranchMarker<'_> {
    SlotBranchMarker {
        prefix: "CMA slot ",
        operation,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures slot_worktree_name_rule(workspace, name, expected_workspace, expected_name, matches)))]
pub fn slot_worktree_name(
    workspace: &[u8],
    name: &[u8],
    expected_workspace: &[u8],
    expected_name: &[u8],
) -> bool {
    crate::enforcement::exact_bytes(workspace, expected_workspace)
        && crate::enforcement::exact_bytes(name, expected_name)
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures slot_worktree_evidence_rule(previous, operation, expected, found)))]
pub fn slot_worktree_evidence(
    previous: Option<bool>,
    operation: &[u8],
    expected: &[u8],
) -> Result<bool, ()> {
    if previous.is_some() {
        Err(())
    } else {
        Ok(crate::enforcement::exact_bytes(operation, expected))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentStopScope {
    Sandbox,
    Credential,
    AgentSlot,
    Workspace,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allow => ensures slot_stop_scope_rule(scope, allow)))]
pub fn slot_stop_scope(scope: AgentStopScope) -> bool {
    !matches!(scope, AgentStopScope::Sandbox | AgentStopScope::Credential)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentRestartEffect<O, S, L> {
    Stop(S),
    Reopen(O, L),
    Done,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_restart_effects_rule(dormant, slot, operation, launch, plan)))]
pub fn slot_restart_effects<O, S, L>(
    dormant: bool,
    slot: S,
    operation: O,
    launch: L,
) -> [AgentRestartEffect<O, S, L>; 2] {
    if dormant {
        [
            AgentRestartEffect::Stop(slot),
            AgentRestartEffect::Reopen(operation, launch),
        ]
    } else {
        [
            AgentRestartEffect::Reopen(operation, launch),
            AgentRestartEffect::Done,
        ]
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SlotWriterView<'a> {
    pub boot: &'a str,
    pub operation: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(owns => ensures slot_writer_view_rule(current, boot, operation, owns)))]
pub fn slot_writer_view(current: Option<SlotWriterView<'_>>, boot: &str, operation: &[u8]) -> bool {
    match current {
        Some(writer) => {
            writer.boot == boot && crate::enforcement::exact_bytes(writer.operation, operation)
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SlotWriterPlan<'a> {
    Proceed,
    AuditPriorBoot(&'a str),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_writer_plan_rule(preclaimed, current, boot, operation, plan)))]
pub fn slot_writer_plan<'a>(
    preclaimed: bool,
    current: Option<SlotWriterView<'a>>,
    boot: &str,
    operation: &[u8],
) -> SlotWriterPlan<'a> {
    if preclaimed {
        if slot_writer_view(current, boot, operation) {
            SlotWriterPlan::Proceed
        } else {
            SlotWriterPlan::Refuse
        }
    } else {
        match current {
            Some(writer) => SlotWriterPlan::AuditPriorBoot(writer.boot),
            None => SlotWriterPlan::Proceed,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allow => ensures slot_early_writer_rule(retained, allow)))]
pub fn slot_early_writer<T>(retained: &Option<T>) -> bool {
    retained.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures slot_spawn_releases_writer_rule(raw_error, clear)))]
pub fn slot_spawn_releases_writer(raw_error: Option<i32>) -> bool {
    raw_error.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(directory => ensures slot_spawn_directory_rule(worktree_published, worktree, home, directory)))]
pub fn slot_spawn_directory<T>(worktree_published: bool, worktree: T, home: T) -> T {
    if worktree_published {
        worktree
    } else {
        home
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SlotSpawnCustody<G, C> {
    Verified(G),
    Unconfirmed(C),
}

#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures slot_spawn_custody_rule(observed, cgroup, custody)))]
pub fn slot_spawn_custody<G, C, E>(
    observed: Option<Result<G, E>>,
    cgroup: C,
) -> SlotSpawnCustody<G, C> {
    match observed {
        Some(Ok(group)) => SlotSpawnCustody::Verified(group),
        _ => SlotSpawnCustody::Unconfirmed(cgroup),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SlotLaunchEnvironment<H, B> {
    pub home: (&'static str, H),
    pub browser: (&'static str, B),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_launch_environment_rule(home, browser, plan)))]
pub fn slot_launch_environment<H, B>(home: H, browser: B) -> SlotLaunchEnvironment<H, B> {
    SlotLaunchEnvironment {
        home: ("HOME", home),
        browser: ("CMA_BROWSER_SOCKET", browser),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SlotStopReceipt<O, S> {
    pub operation: O,
    pub slot: S,
    pub live_processes: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures slot_stop_receipt_rule(operation, slot, receipt)))]
pub fn slot_stop_receipt<O, S>(operation: O, slot: S) -> SlotStopReceipt<O, S> {
    SlotStopReceipt {
        operation,
        slot,
        live_processes: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(owns => ensures slot_receipt_operation_rule(bound, offered, owns)))]
pub fn slot_receipt_operation(bound: Option<&[u8]>, offered: &[u8]) -> bool {
    match bound {
        Some(operation) => crate::enforcement::exact_bytes(operation, offered),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures slot_incarnation_rule(value, valid)))]
pub fn slot_incarnation(value: &[u8]) -> bool {
    crate::enforcement::lower_hex(value, 64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotReceiptResources<'a> {
    pub slot: &'a [u8],
    pub worktree: &'a [u8],
    pub branch: &'a [u8],
    pub base: &'a [u8],
    pub home: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures slot_receipt_resources_rule(observed, expected, matched)))]
pub fn slot_receipt_resources(
    observed: Option<SlotReceiptResources<'_>>,
    expected: SlotReceiptResources<'_>,
) -> bool {
    match observed {
        Some(current) => {
            exact_bytes(current.slot, expected.slot)
                && exact_bytes(current.worktree, expected.worktree)
                && exact_bytes(current.branch, expected.branch)
                && exact_bytes(current.base, expected.base)
                && exact_bytes(current.home, expected.home)
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures slot_registration_fallback_rule(expected, observed, selected)))]
pub fn slot_registration_fallback<'a, T>(
    expected: &Option<T>,
    observed: &'a Option<T>,
) -> Option<&'a T> {
    if expected.is_none() {
        observed.as_ref()
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(binding => ensures slot_preparation_cleanup_rule(preclaimed, retained, binding)))]
pub fn slot_preparation_cleanup<T>(preclaimed: bool, retained: T) -> Option<T> {
    if preclaimed {
        Some(retained)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures slot_registration_path_rule(observed, expected, matched)))]
pub fn slot_registration_path(
    observed: Option<&[crate::filesystem_rules::PathPart<'_>]>,
    expected: &[crate::filesystem_rules::PathPart<'_>],
) -> bool {
    match observed {
        Some(current) => {
            current.len() == expected.len()
                && crate::filesystem_rules::path_components_equal(
                    current,
                    0,
                    expected,
                    0,
                    expected.len(),
                )
        }
        None => false,
    }
}
