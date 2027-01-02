//! Plans for the paired in-memory workspace write and publication lookup.

use crate::memory_effect::WorkspaceEffect;
use crate::writer::{
    cap_expiry, next_revision, numbered_expiry_first, ordinary_write, paired_write, OrdinaryWrite,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("memory_write_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryWriteRequest<'a> {
    pub previous_revision: u64,
    pub work_fence: u64,
    pub holder: String,
    pub now: &'a str,
    pub requested_expiry: String,
    pub numbered_expiry: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryWrite<Effect> {
    pub revision: u64,
    pub holder: String,
    pub fence: u64,
    pub next_fence: u64,
    pub expiry: String,
    pub effect: Effect,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryWriteError {
    InvalidLease,
    FenceExhausted,
    RevisionExhausted,
}

/// Rule — Produce the complete ordinary and numbered replacements, or refuse before either write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_write_result(effect, request, result)))]
pub fn plan_memory_write<Target, Agent, Tree, Directory>(
    effect: WorkspaceEffect<Target, Agent, Tree, Directory>,
    request: MemoryWriteRequest<'_>,
) -> Result<MemoryWrite<WorkspaceEffect<Target, Agent, Tree, Directory>>, MemoryWriteError> {
    let paired = paired_write(
        &effect.lease,
        request.work_fence,
        request.requested_expiry,
        request.numbered_expiry,
    );
    let expiry = paired.ordinary_expiry;
    let (fence, next_fence) = match ordinary_write(
        paired.binding.work_fence,
        request.holder.as_str(),
        request.now,
        &expiry,
    ) {
        OrdinaryWrite::Install { fence, next_fence } => (fence, next_fence),
        OrdinaryWrite::InvalidLease => return Err(MemoryWriteError::InvalidLease),
        OrdinaryWrite::Exhausted => return Err(MemoryWriteError::FenceExhausted),
    };
    let revision =
        next_revision(request.previous_revision).ok_or(MemoryWriteError::RevisionExhausted)?;
    Ok(MemoryWrite {
        revision,
        holder: request.holder,
        fence,
        next_fence,
        expiry,
        effect,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OrdinaryCustody<'a> {
    pub holder: &'a str,
    pub fence: u64,
    pub expiry: &'a str,
}

/// Rule — Only an unchanged ordinary holder and fence can extend the recorded expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_result(previous, actual, result)))]
pub fn ordinary_renews(previous: OrdinaryCustody<'_>, actual: OrdinaryCustody<'_>) -> bool {
    previous.holder == actual.holder
        && previous.fence == actual.fence
        && !numbered_expiry_first(previous.expiry.as_bytes(), actual.expiry.as_bytes())
}

/// The retained lease choice after the ordinary claim was confirmed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryWorkspaceRenewal {
    Decline,
    Legacy,
    Numbered(ActiveOpLease),
}

// Rule — A numbered renewal must retain the stored kind and ordinary holder.
// The Domain renews the original lease using the sampled time. Both absent is
// the only legacy route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_workspace_renewal_result(kind, incumbent, holder, now_ms, result),
))]
pub fn memory_workspace_renewal(
    kind: Option<MajorOpKind>,
    incumbent: Option<&ActiveOpLease>,
    holder: &str,
    now_ms: i64,
) -> MemoryWorkspaceRenewal {
    match (kind, incumbent) {
        (None, None) => MemoryWorkspaceRenewal::Legacy,
        (Some(kind), Some(lease)) => {
            let observed = lease.observe();
            if observed.kind as u8 != kind as u8 || observed.owner != holder {
                return MemoryWorkspaceRenewal::Decline;
            }
            match lease.renew(now_ms) {
                Some(renewed) => MemoryWorkspaceRenewal::Numbered(renewed),
                None => MemoryWorkspaceRenewal::Decline,
            }
        }
        _ => MemoryWorkspaceRenewal::Decline,
    }
}

// Rule — Keep the later ordinary expiry, bounded by the renewed numbered
// lease when one is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_workspace_renewal_expiry_result(current, requested, numbered, result),
))]
pub fn memory_workspace_renewal_expiry(
    current: String,
    requested: String,
    numbered: Option<String>,
) -> String {
    let current_text = current.as_str();
    let requested_text = requested.as_str();
    let ordinary = if numbered_expiry_first(current_text.as_bytes(), requested_text.as_bytes()) {
        current
    } else {
        requested
    };
    match numbered {
        Some(numbered) => cap_expiry(ordinary, numbered),
        None => ordinary,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PublicationLookupError {
    MissingEffect,
    MissingWorkspace,
}

/// Rule — A missing effect takes priority over a missing Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_records_result(effect, workspace, result)))]
pub fn publication_records<T, U>(
    effect: Option<T>,
    workspace: Option<U>,
) -> Result<(T, U), PublicationLookupError> {
    let effect = effect.ok_or(PublicationLookupError::MissingEffect)?;
    let workspace = workspace.ok_or(PublicationLookupError::MissingWorkspace)?;
    Ok((effect, workspace))
}
