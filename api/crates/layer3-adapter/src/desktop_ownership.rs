//! Receiver-enforced authority for one Sandbox desktop stream.

pub mod diagnostics;
pub mod wire {
    //! Authenticated receiver messages. External handles are adapter assertions;
    //! the receiver separately checks its locally assigned Sandbox and boot.
    pub(crate) use cma_runtime_wire::desktop_ownership::wire::desktop_refusal_state;
    pub use cma_runtime_wire::desktop_ownership::wire::{
        is_failed_desktop_header, DESKTOP_OWNER_HEADER, DESKTOP_RECEIVER_LEASE_MS,
        DESKTOP_STATE_FAILED, DESKTOP_STATE_HEADER, DESKTOP_STATE_STARTING,
    };

    pub use cma_runtime_wire::desktop_ownership::wire::{
        DesktopAcknowledgement, DesktopChallengeRequest, DesktopConfirmation,
    };
}

/// Explicit receiver-fencing disposition for a failed owned desktop open.
/// Fail closed (`claim_released == false`) unless the adapter explicitly proves
/// zero receiver effect or an acknowledged exact-claim revocation.
#[derive(Debug)]
pub struct DesktopOpenError {
    pub error: crate::AdapterError,
    claim_released: bool,
}

impl DesktopOpenError {
    pub fn uncertain(error: crate::AdapterError) -> Self {
        Self {
            error,
            claim_released: false,
        }
    }

    pub fn released(error: crate::AdapterError) -> Self {
        Self {
            error,
            claim_released: true,
        }
    }

    pub fn claim_released(&self) -> bool {
        self.claim_released
    }
}

/// Concrete transport reached through the existing adapter/backend selection.
/// Absence is unsupported; it must never select a legacy stream as a fallback.
#[async_trait::async_trait]
pub trait DesktopOwnedRuntime: Send + Sync {
    /// An advisory read for discovery. Older receivers keep the existing descriptor contract.
    async fn check_readiness(
        &self,
        _: &crate::RuntimeHandle,
        _: &str,
        expected_boot: Option<&str>,
        _: Option<&crate::RuntimeStatusRequest>,
    ) -> crate::Result<()> {
        if expected_boot.is_some() {
            return Err(crate::AdapterError::Unavailable(
                "desktop readiness did not prove the runtime boot".into(),
            ));
        }
        Ok(())
    }

    async fn challenge(
        &self,
        handle: &crate::RuntimeHandle,
    ) -> crate::Result<DesktopOwnershipChallenge>;
    async fn open(
        &self,
        handle: &crate::RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> crate::Result<crate::DesktopConnectionHandle>;

    /// The default open can fail after the receiver installs ownership.
    async fn open_fenced(
        &self,
        handle: &crate::RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> std::result::Result<crate::DesktopConnectionHandle, DesktopOpenError> {
        self.open(handle, owner, challenge)
            .await
            .map_err(DesktopOpenError::uncertain)
    }
}

pub async fn open_adapter_fenced(
    adapter: &dyn crate::SandboxAdapter,
    handle: &crate::RuntimeHandle,
    owner: &DesktopOwnership,
    challenge: &DesktopOwnershipChallenge,
) -> std::result::Result<crate::DesktopConnectionHandle, DesktopOpenError> {
    if let Some(port) = adapter.desktop_ownership(handle) {
        return port.open_fenced(handle, owner, challenge).await;
    }
    adapter
        .open_desktop_owned(handle, owner, challenge)
        .await
        .map_err(DesktopOpenError::uncertain)
}

pub(crate) fn required(
    port: Option<&dyn DesktopOwnedRuntime>,
) -> crate::Result<&dyn DesktopOwnedRuntime> {
    port.ok_or_else(|| {
        crate::AdapterError::Unsupported("runtime desktop ownership is unavailable".into())
    })
}

pub(crate) async fn challenge(
    port: Option<&dyn DesktopOwnedRuntime>,
    handle: &crate::RuntimeHandle,
) -> crate::Result<DesktopOwnershipChallenge> {
    required(port)?.challenge(handle).await
}

pub(crate) async fn open(
    port: Option<&dyn DesktopOwnedRuntime>,
    handle: &crate::RuntimeHandle,
    owner: &DesktopOwnership,
    challenge: &DesktopOwnershipChallenge,
) -> crate::Result<crate::DesktopConnectionHandle> {
    required(port)?.open(handle, owner, challenge).await
}

/// Authenticated receiver control, independent of desktop frame backpressure.
#[async_trait::async_trait]
pub trait DesktopOwnershipControl: Send + Sync {
    /// Issue before Mongo renewal; the receiver owns the original deadline.
    async fn ownership_challenge(&self) -> crate::Result<DesktopOwnershipChallenge> {
        Err(crate::AdapterError::Unsupported(
            "desktop ownership challenge".into(),
        ))
    }

    /// Consume the challenge once and acknowledge its original deadline.
    async fn renew_ownership(
        &self,
        _: &DesktopOwnership,
        _: &DesktopOwnershipChallenge,
    ) -> crate::Result<()> {
        Err(crate::AdapterError::Unsupported(
            "desktop ownership renewal".into(),
        ))
    }

    /// Success proves exact-claim revocation and drained input at the receiver.
    /// Uncertainty must never authorize early durable claim release.
    async fn revoke_ownership(&self, _: &DesktopOwnership) -> crate::Result<()> {
        Err(crate::AdapterError::Unsupported(
            "desktop ownership revocation".into(),
        ))
    }
}

pub use cma_runtime_wire::desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge};

#[cfg(test)]
mod tests;
