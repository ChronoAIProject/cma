//! Qualification of Workspace profile bootstrap against the retained Sandbox.

use crate::lease::{MajorOpKind, OpExecPhase};
use crate::profiles::WorkspaceProfileRef;
use crate::status::{SandboxStatus, WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_bootstrap_spec.rs");

/// The raw lease and state under a Lifecycle-origin Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleBootstrap<'a> {
    pub origin_operation: &'a str,
    pub lease: Option<(MajorOpKind, OpExecPhase, &'a [u8])>,
    pub has_suspension: bool,
    pub retired: bool,
    pub failed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BootstrapParent<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub lifecycle: Option<LifecycleBootstrap<'a>>,
    pub profiles: &'a [WorkspaceProfileRef],
    pub credential_delivered: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BootstrapWorkspace<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub status: WorkspaceStatus,
    pub profile_slot: Option<u16>,
    pub profile_id: &'a str,
    pub profile_revision: u32,
    pub has_work_lease: bool,
    pub failed: bool,
    pub removed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BootstrapRuntime<'a> {
    pub high_water: u64,
    pub binding: Option<(Option<u64>, Option<&'a str>)>,
    /// Receipt presence and release state from one retained Home.
    pub home: Option<(bool, bool)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BootstrapUse {
    Prepare,
    Inspect,
}

/// Rule — The stored Create lease ID is exactly the Create namespace and target Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_lease_id_rule(operation, sandbox, result)))]
pub fn is_create_lease_id(operation: &[u8], sandbox: &[u8]) -> bool {
    let prefix = [b'c', b'r', b'e', b'a', b't', b'e', b':'];
    if operation.len() < prefix.len() || operation.len() - prefix.len() != sandbox.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix@ == create_prefix(),
            index <= prefix.len(),
            operation.len() == prefix.len() + sandbox.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] operation@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if operation[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix@ == create_prefix(),
            index <= sandbox.len(),
            operation.len() == prefix.len() + sandbox.len(),
            forall|i: int| 0 <= i < prefix.len() ==> #[trigger] operation@[i] == prefix@[i],
            forall|i: int| 0 <= i < index ==> #[trigger] operation@[prefix.len() + i] == sandbox@[i],
        decreases sandbox.len() - index,
    ))]
    while index < sandbox.len() {
        if operation[prefix.len() + index] != sandbox[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let expected = create_prefix() + sandbox@;
        assert(operation@ =~= expected) by {
            assert forall|i: int| 0 <= i < operation@.len()
                implies #[trigger] operation@[i] == expected[i] by {
                if i >= prefix.len() {
                    assert(operation@[prefix.len() + (i - prefix.len())] == sandbox@[i - prefix.len()]);
                }
            }
        }
    }
    true
}

/// Rule — Early Lifecycle work belongs only to the original admitted operation and its executing Create lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_bootstrap_rule(status, sandbox, requested, retained, result)))]
pub fn lifecycle_bootstrap_allows(
    status: SandboxStatus,
    sandbox: &[u8],
    requested: &str,
    retained: Option<LifecycleBootstrap<'_>>,
) -> bool {
    let Some(retained) = retained else {
        return false;
    };
    matches!(status, SandboxStatus::Provisioning)
        && retained.origin_operation == requested
        && !retained.has_suspension
        && !retained.retired
        && !retained.failed
        && match retained.lease {
            Some((
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox,
                OpExecPhase::Executing,
                operation,
            )) => is_create_lease_id(operation, sandbox),
            _ => false,
        }
}

/// Rule — The declared index must select the same Workspace profile ID and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_profile_slot_rule(profiles, index, id, revision, result)))]
pub fn workspace_profile_slot_matches(
    profiles: &[WorkspaceProfileRef],
    index: Option<u16>,
    id: &str,
    revision: u32,
) -> bool {
    let Some(index) = index else {
        return true;
    };
    let index = index as usize;
    if index >= profiles.len() {
        return false;
    }
    let reference = &profiles[index];
    reference.id.as_str() == id && reference.revision == revision
}

/// Rule — Prepare requires a Preparing child. Inspection may also replay a settled Ready child on the same bound parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_bootstrap_rule(parent, child, runtime, usage, result)))]
pub fn workspace_bootstrap_allows(
    parent: BootstrapParent<'_>,
    child: BootstrapWorkspace<'_>,
    runtime: BootstrapRuntime<'_>,
    usage: BootstrapUse,
) -> bool {
    if !matches!(parent.status, SandboxStatus::Provisioning)
        || child.sandbox_id != parent.sandbox_id
        || child.owner != parent.owner
        || !parent.credential_delivered
    {
        return false;
    }
    if let Some(retained) = parent.lifecycle {
        if !lifecycle_bootstrap_allows(
            parent.status,
            parent.sandbox_id.as_bytes(),
            retained.origin_operation,
            Some(retained),
        ) {
            return false;
        }
    }
    match (usage, child.status) {
        (_, WorkspaceStatus::Preparing) => {}
        (BootstrapUse::Inspect, WorkspaceStatus::Ready)
            if !child.has_work_lease && !child.failed && !child.removed => {}
        _ => return false,
    }
    let Some(index) = child.profile_slot else {
        return false;
    };
    let Some((Some(generation), Some(boot))) = runtime.binding else {
        return false;
    };
    generation > 0
        && generation == runtime.high_water
        && !boot.is_empty()
        && matches!(runtime.home, Some((true, false)))
        && workspace_profile_slot_matches(
            parent.profiles,
            Some(index),
            child.profile_id,
            child.profile_revision,
        )
}

/// Match the retained Workspace to the same Sandbox, owner and profile slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_bootstrap_lineage_rule(parent, child, result)))]
pub fn workspace_bootstrap_lineage(parent: BootstrapParent<'_>, child: BootstrapWorkspace<'_>) -> bool {
    if child.owner != parent.owner || child.sandbox_id != parent.sandbox_id {
        return false;
    }
    let Some(slot) = child.profile_slot else {
        return false;
    };
    workspace_profile_slot_matches(
        parent.profiles, Some(slot), child.profile_id, child.profile_revision,
    )
        && matches!(child.status, WorkspaceStatus::Preparing | WorkspaceStatus::Ready)
        && !child.failed
        && !child.removed
}

/// Defer child preparation while the original create has yet to deliver its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_preparation_deferred_rule(parent, child, recovery_present, runtime_present, result)))]
pub fn workspace_preparation_deferred(
    parent: BootstrapParent<'_>,
    child: BootstrapWorkspace<'_>,
    recovery_present: bool,
    runtime_present: bool,
) -> bool {
    let Some(retained) = parent.lifecycle else {
        return false;
    };
    lifecycle_bootstrap_allows(
        parent.status, parent.sandbox_id.as_bytes(), retained.origin_operation, Some(retained),
    ) && workspace_bootstrap_lineage(parent, child)
        && matches!(child.status, WorkspaceStatus::Preparing)
        && !recovery_present
        && (!parent.credential_delivered || !runtime_present)
}
