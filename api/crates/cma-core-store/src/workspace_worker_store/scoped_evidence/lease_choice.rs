//! Workspace lease route and result mapping over the existing Runner plans.

use cma_operation_runner::{
    claim::Probe,
    writer::{plan_removal, ClaimRequest, LeasePlan, ObservedCustody, RemovalSnapshot},
};
use cma_runtime_wire::agent_process_identity::{parse_decimal, unsigned_decimal_text};
use cma_sandbox_domain::{
    lease::{valid_removal, ActiveOpLease, RemovalIdentity},
    status::WorkspaceStatus,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_choice_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreationRead<T> {
    Start,
    Decode(T),
    Decline,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures workspace_creation_read(probe, operation, read)))]
pub fn creation_read<T>(probe: Probe, operation: Option<T>) -> CreationRead<T> {
    match (probe, operation) {
        (Probe::Start, None) => CreationRead::Start,
        (Probe::Decode, Some(value)) => CreationRead::Decode(value),
        _ => CreationRead::Decline,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreationId<'a> {
    pub prefix: &'static str,
    pub workspace: &'a str,
    pub suffix: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_creation_id(workspace, plan)))]
pub fn creation_id(workspace: &str) -> CreationId<'_> {
    CreationId {
        prefix: "workspace:",
        workspace,
        suffix: ":create",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_creation_result(plan, incumbent, result)))]
pub fn creation_result(
    plan: LeasePlan,
    incumbent: Option<ActiveOpLease>,
) -> Result<Option<ActiveOpLease>, ()> {
    match plan {
        LeasePlan::Replace(lease) => Ok(Some(lease)),
        LeasePlan::Resume => match incumbent {
            Some(lease) => Ok(Some(lease)),
            None => Err(()),
        },
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Restart(_) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_removal_result(plan, result)))]
pub fn removal_result(plan: LeasePlan) -> Result<Option<ActiveOpLease>, ()> {
    match plan {
        LeasePlan::Replace(lease) | LeasePlan::Restart(lease) => Ok(Some(lease)),
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Resume => Err(()),
    }
}

// Rule — Return the remaining bytes only when the requested prefix matches exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_suffix_rule(raw@, prefix@, result)))]
pub fn removal_suffix<'a>(raw: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if raw.len() < prefix.len() {
        return None;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix.len() <= raw.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] raw@[i] == prefix@[i],
    ))]
    for index in 0..prefix.len() {
        if raw[index] != prefix[index] {
            return None;
        }
    }
    Some(&raw[prefix.len()..])
}

// Rule — Decode only this Workspace's admitted removal or predecessor-fence restart identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_removal_identity_rule(workspace, operation_id, result)))]
pub fn scoped_removal_identity(workspace: &str, operation_id: &str) -> Option<RemovalIdentity> {
    let mut prefix = "workspace:".to_owned();
    prefix.push_str(workspace);
    let remainder = removal_suffix(operation_id.as_bytes(), prefix.as_str().as_bytes())?;
    let (digits, predecessor) = match removal_suffix(remainder, b":remove:") {
        Some(digits) => (digits, false),
        None => (removal_suffix(remainder, b":remove-after:")?, true),
    };
    let number = if digits.len() == 1 && digits[0] == b'1' {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(digits@ =~= seq![b'1']); }
        1
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(!(digits@ =~= seq![b'1'])); }
        parse_decimal(digits)?
    };
    Some(if predecessor {
        RemovalIdentity::PredecessorFence(number)
    } else {
        RemovalIdentity::Revision(number)
    })
}

// Rule — Bind the Workspace identity and the incumbent's write fence to the Runner inputs.
#[cfg_attr(verus_keep_ghost, verus_spec(snapshot => ensures
    scoped_removal_snapshot(workspace, status, revision, lease, custody, target_present, snapshot),
))]
pub fn scoped_removal_inputs<'a>(
    workspace: &str,
    status: WorkspaceStatus,
    revision: u64,
    lease: &'a ActiveOpLease,
    custody: ObservedCustody,
    target_present: bool,
) -> RemovalSnapshot<'a> {
    let observed = lease.observe();
    let identity = scoped_removal_identity(workspace, observed.id);
    let mut successor_id = "workspace:".to_owned();
    successor_id.push_str(workspace);
    successor_id.push_str(":remove-after:");
    successor_id.push_str(&unsigned_decimal_text(observed.fence));
    RemovalSnapshot {
        workspace_status: status,
        lease,
        custody,
        target_present,
        valid_removal: valid_removal(status, revision, lease, identity),
        successor_id,
    }
}

// Rule — Plan custody using the complete removal evidence from this Workspace and incumbent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    scoped_removal_plan_rule(workspace, status, revision, lease, custody, target_present, request, result),
))]
pub fn plan_scoped_removal(
    workspace: &str,
    status: WorkspaceStatus,
    revision: u64,
    lease: &ActiveOpLease,
    custody: ObservedCustody,
    target_present: bool,
    request: ClaimRequest,
) -> LeasePlan {
    let snapshot = scoped_removal_inputs(workspace, status, revision, lease, custody, target_present);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost before = snapshot;
        let ghost claim = request;
    }
    let result = plan_removal(snapshot, request);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(removal_plan_result(before, claim, result));
        assert(exists |snapshot: RemovalSnapshot|
            scoped_removal_snapshot(workspace, status, revision, lease, custody, target_present, snapshot)
            && #[trigger] removal_plan_result(snapshot, claim, result));
    }
    result
}
