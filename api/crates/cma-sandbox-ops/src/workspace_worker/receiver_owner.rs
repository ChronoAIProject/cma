//! Qualify Workspace mutation custody under the original Sandbox receiver.
use std::{fmt::Display, future::Future};

use layer2_core::sandbox::Sandbox;
use layer3_adapter::RuntimeHandle;
use tokio::time::Instant;

use super::receiver_rules::{
    workspace_owner_check, workspace_owner_entry, WorkspaceOwnerCheck, WorkspaceOwnerEntry,
};

pub struct ObservedWorkspaceReceiver<T> {
    pub receiver: T,
    pub handle: RuntimeHandle,
    pub valid_until: Instant,
}

pub enum WorkspaceCustodyRead<T, E> {
    RoutingUnavailable,
    WorkScopeUnavailable,
    Confirmed(Result<Option<ObservedWorkspaceReceiver<T>>, E>),
}

pub enum WorkspaceOwner<C, T> {
    Unowned,
    Refused,
    Confirmed(C, T),
}

// formal: blocked — Observe the original routing and renewable receiver and sample the deadline only for the matching runtime. | Agent Manager placement, Store future and Tokio Instant | workspace_owner_entry and workspace_owner_check | workspace_receiver::confirmation_keeps_the_original_owner
pub async fn confirm_workspace_owner<C, T, E, Read, ReadResult>(
    custody: Option<C>,
    parent: &Sandbox,
    runtime: &RuntimeHandle,
    read: Read,
    clock: impl FnOnce() -> Instant,
) -> WorkspaceOwner<C, T>
where
    C: Copy,
    E: Display,
    Read: FnOnce(C) -> ReadResult,
    ReadResult: Future<Output = WorkspaceCustodyRead<T, E>>,
{
    let custody = match workspace_owner_entry(custody, parent.status) {
        WorkspaceOwnerEntry::Unowned => return WorkspaceOwner::Unowned,
        WorkspaceOwnerEntry::Refused => {
            tracing::warn!(target: "cma::sandbox::workspace_worker::owner", sandbox_id = %parent.id, status = ?parent.status, reason = "parent_status_not_bootstrapped", "Workspace Sandbox receiver custody unconfirmed");
            return WorkspaceOwner::Refused;
        }
        WorkspaceOwnerEntry::Confirm(custody) => custody,
    };

    let confirmed = match read(custody).await {
        WorkspaceCustodyRead::RoutingUnavailable => {
            tracing::warn!(target: "cma::sandbox::workspace_worker::owner", sandbox_id = %parent.id, reason = "routing_snapshot_unavailable", "Workspace Sandbox receiver custody unconfirmed");
            return WorkspaceOwner::Refused;
        }
        WorkspaceCustodyRead::WorkScopeUnavailable => {
            tracing::warn!(target: "cma::sandbox::workspace_worker::owner", sandbox_id = %parent.id, reason = "routing_work_scope_unavailable", "Workspace Sandbox receiver custody unconfirmed");
            return WorkspaceOwner::Refused;
        }
        WorkspaceCustodyRead::Confirmed(Ok(Some(confirmed))) => confirmed,
        WorkspaceCustodyRead::Confirmed(Ok(None)) => {
            tracing::warn!(target: "cma::sandbox::workspace_worker::owner", sandbox_id = %parent.id, status = ?parent.status, reason = "custody_not_confirmed", "Workspace Sandbox receiver custody unconfirmed");
            return WorkspaceOwner::Refused;
        }
        WorkspaceCustodyRead::Confirmed(Err(error)) => {
            tracing::warn!(
                target: "cma::sandbox::workspace_worker::owner",
                sandbox_id = %parent.id,
                %error,
                "Workspace Sandbox receiver custody was unavailable"
            );
            return WorkspaceOwner::Refused;
        }
    };
    let (expected, observed) = (runtime.as_str(), confirmed.handle.as_str());
    let check = workspace_owner_check(expected, observed, None);
    if check == WorkspaceOwnerCheck::ReadClock {
        let remaining = clock().cmp(&confirmed.valid_until);
        if workspace_owner_check(expected, observed, Some(remaining))
            == WorkspaceOwnerCheck::Confirmed
        {
            return WorkspaceOwner::Confirmed(custody, confirmed.receiver);
        }
    }
    tracing::warn!(target: "cma::sandbox::workspace_worker::owner", sandbox_id = %parent.id, reason = "confirmed_handle_mismatch_or_expired", "Workspace Sandbox receiver custody unconfirmed");
    WorkspaceOwner::Refused
}
