//! Shared desktop admission before opening any provider connection.

use async_trait::async_trait;
use cma_runtime_wire::desktop_ownership::DesktopOwnership;
use cma_types::SandboxId;

use super::SandboxStoreError;
use crate::runtime_binding::RuntimeBinding;

#[derive(Clone)]
pub struct DesktopSessionRequest {
    pub sandbox_id: SandboxId,
    pub session_id: String,
    /// Exact authorized binding: a delayed open cannot attach to a replacement.
    pub runtime: RuntimeBinding,
}

/// Short lived owner-facing terminal/desktop session leases. The lease is
/// additive evidence for inactivity and is fenced by the store adapter so a
/// concurrent open stream cannot race a pause admission.
#[async_trait]
pub trait SandboxSessionStore: Send + Sync {
    /// Replica-mode claims serialize with maintenance and all other desktop opens.
    /// Unsupported adapters refuse; they must never fall back to a local lock.
    // formal: no decision — A store without shared desktop sessions always refuses.
    async fn acquire_exclusive_sandbox_session(
        &self,
        _: &DesktopSessionRequest,
    ) -> Result<DesktopOwnership, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "shared desktop sessions unavailable".into(),
        ))
    }

    // formal: no decision — A store without shared desktop sessions always refuses.
    async fn renew_exclusive_sandbox_session(
        &self,
        _: &DesktopSessionRequest,
        _: &DesktopOwnership,
    ) -> Result<DesktopOwnership, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "shared desktop sessions unavailable".into(),
        ))
    }

    /// Invoke only after receiver revocation; uncertainty is recovered by expiry.
    // formal: no decision — A store without shared desktop sessions always refuses.
    async fn release_exclusive_sandbox_session(
        &self,
        _: &DesktopOwnership,
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "shared desktop sessions unavailable".into(),
        ))
    }

    async fn open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
    ) -> Result<(), SandboxStoreError>;

    async fn renew_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
    ) -> Result<(), SandboxStoreError>;

    async fn close_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
    ) -> Result<(), SandboxStoreError>;

    async fn has_open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError>;
}
