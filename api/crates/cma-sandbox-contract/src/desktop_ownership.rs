//! Receiver-enforced authority for one Sandbox desktop stream.

pub mod diagnostics;
pub mod rules;
use cma_runtime_wire::{runtime::RuntimeHandle, runtime_status::RuntimeStatusRequest};
use rules::{desktop_port_route, desktop_readiness_allowed, DesktopPortRoute};
pub mod wire {
    //! Authenticated receiver messages. External handles are adapter assertions;
    //! the receiver separately checks its locally assigned Sandbox and boot.
    pub use cma_runtime_wire::desktop_ownership::wire::desktop_refusal_state;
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
    // formal: no decision — Construct the original uncertain failure with the supplied error.
    pub fn uncertain(error: crate::AdapterError) -> Self {
        Self {
            error,
            claim_released: false,
        }
    }

    // formal: no decision — Construct the original released failure with the supplied error.
    pub fn released(error: crate::AdapterError) -> Self {
        Self {
            error,
            claim_released: true,
        }
    }

    // formal: no decision — Read the retained exact original release disposition.
    pub fn claim_released(&self) -> bool {
        self.claim_released
    }
}

/// Concrete transport reached through the existing adapter/backend selection.
/// Absence is unsupported; it must never select a legacy stream as a fallback.
#[async_trait::async_trait]
pub trait DesktopOwnedRuntime: Send + Sync {
    /// An advisory read for discovery. Older receivers keep the existing descriptor contract.
    // formal: core — Permit the default advisory read only without an expected boot. | desktop_ownership::rules::desktop_readiness_allowed
    async fn check_readiness(
        &self,
        _: &RuntimeHandle,
        _: &str,
        expected_boot: Option<&str>,
        _: Option<&RuntimeStatusRequest>,
    ) -> crate::Result<()> {
        if !desktop_readiness_allowed(expected_boot) {
            return Err(crate::AdapterError::Unavailable(
                "desktop readiness did not prove the runtime boot".into(),
            ));
        }
        Ok(())
    }

    async fn challenge(&self, handle: &RuntimeHandle) -> crate::Result<DesktopOwnershipChallenge>;
    async fn open(
        &self,
        handle: &RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> crate::Result<DesktopConnectionHandle>;

    /// The default open can fail after the receiver installs ownership.
    // formal: blocked — Preserve the original desktop open with its uncertain default error. | Original desktop transport effect | Map the original open failure to uncertainty without authorizing release. | desktop_ownership::tests::default_desktop_routes_fail_closed_and_preserve_exact_port
    async fn open_fenced(
        &self,
        handle: &RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> std::result::Result<DesktopConnectionHandle, DesktopOpenError> {
        self.open(handle, owner, challenge)
            .await
            .map_err(DesktopOpenError::uncertain)
    }
}

// formal: blocked — Open through the exact available owned desktop port, otherwise invoke the original adapter fallback. | Desktop transport effect | Use the checked optional port and evaluate the fallback only on absence; its error remains uncertain. | desktop_ownership::tests::default_desktop_routes_fail_closed_and_preserve_exact_port
pub async fn open_adapter_fenced<F>(
    port: Option<&dyn DesktopOwnedRuntime>,
    handle: &RuntimeHandle,
    owner: &DesktopOwnership,
    challenge: &DesktopOwnershipChallenge,
    fallback: impl FnOnce() -> F,
) -> std::result::Result<DesktopConnectionHandle, DesktopOpenError>
where
    F: std::future::Future<Output = crate::Result<DesktopConnectionHandle>>,
{
    match desktop_port_route(port) {
        DesktopPortRoute::Owned(port) => port.open_fenced(handle, owner, challenge).await,
        DesktopPortRoute::Fallback => fallback().await.map_err(DesktopOpenError::uncertain),
    }
}

// formal: core — Require the actual provided desktop ownership port. | desktop_ownership::rules::desktop_port_route
pub fn required(port: Option<&dyn DesktopOwnedRuntime>) -> crate::Result<&dyn DesktopOwnedRuntime> {
    match desktop_port_route(port) {
        DesktopPortRoute::Owned(port) => Ok(port),
        DesktopPortRoute::Fallback => Err(crate::AdapterError::Unsupported(
            "runtime desktop ownership is unavailable".into(),
        )),
    }
}

// formal: blocked — Require the checked port then request the original challenge for the exact runtime. | Desktop receiver transport | Propagate the same refusal. | desktop_ownership::tests::default_desktop_routes_fail_closed_and_preserve_exact_port
pub async fn challenge(
    port: Option<&dyn DesktopOwnedRuntime>,
    handle: &RuntimeHandle,
) -> crate::Result<DesktopOwnershipChallenge> {
    required(port)?.challenge(handle).await
}

// formal: blocked — Require the checked port and invoke the original exact owned open. | Desktop receiver transport | Forward the supplied original identity and challenge. | desktop_ownership::tests::default_desktop_routes_fail_closed_and_preserve_exact_port
pub async fn open(
    port: Option<&dyn DesktopOwnedRuntime>,
    handle: &RuntimeHandle,
    owner: &DesktopOwnership,
    challenge: &DesktopOwnershipChallenge,
) -> crate::Result<DesktopConnectionHandle> {
    required(port)?.open(handle, owner, challenge).await
}

/// Authenticated receiver control, independent of desktop frame backpressure.
#[async_trait::async_trait]
pub trait DesktopOwnershipControl: Send + Sync {
    /// Issue before Mongo renewal; the receiver owns the original deadline.
    // formal: no decision — Return the original unsupported challenge refusal.
    async fn ownership_challenge(&self) -> crate::Result<DesktopOwnershipChallenge> {
        Err(crate::AdapterError::Unsupported(
            "desktop ownership challenge".into(),
        ))
    }

    /// Consume the challenge once and acknowledge its original deadline.
    // formal: no decision — Return the original unsupported renewal refusal.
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
    // formal: no decision — Return the original unsupported revocation refusal.
    async fn revoke_ownership(&self, _: &DesktopOwnership) -> crate::Result<()> {
        Err(crate::AdapterError::Unsupported(
            "desktop ownership revocation".into(),
        ))
    }
}

pub use cma_runtime_wire::desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge};

#[cfg(test)]
mod tests;

/// Original independent receiver control remains alive through frame backpressure.
#[async_trait::async_trait]
pub trait DesktopConnection: Send {
    async fn recv(&mut self) -> crate::Result<Option<crate::DesktopFrame>>;
    async fn send(&mut self, frame: crate::DesktopFrame) -> crate::Result<()>;

    /// An independent control port keeps lease renewal out of the frame loop.
    // formal: no decision — Return the original absent optional control.
    fn ownership_control(&self) -> Option<std::sync::Arc<dyn DesktopOwnershipControl>> {
        None
    }
}
pub type DesktopConnectionHandle = Box<dyn DesktopConnection>;
