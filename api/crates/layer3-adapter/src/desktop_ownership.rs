//! Compatibility names for the canonical desktop ownership and control port.
pub use cma_sandbox_contract::desktop_ownership::{
    diagnostics, wire, DesktopOpenError, DesktopOwnedRuntime, DesktopOwnership,
    DesktopOwnershipChallenge, DesktopOwnershipControl,
};
pub(crate) use cma_sandbox_contract::desktop_ownership::{challenge, open, required};

// formal: blocked — Forward the original concrete adapter port and its lazy legacy fallback. | Desktop ownership effect | Select the actual original port through the canonical Contract owner. | cma_sandbox_contract::desktop_ownership::tests::default_desktop_routes_fail_closed_and_preserve_exact_port
pub async fn open_adapter_fenced(
    adapter: &dyn crate::SandboxAdapter<crate::ConcreteSandboxAdapterTypes>,
    handle: &crate::RuntimeHandle,
    owner: &DesktopOwnership,
    challenge: &DesktopOwnershipChallenge,
) -> std::result::Result<crate::DesktopConnectionHandle, DesktopOpenError> {
    cma_sandbox_contract::desktop_ownership::open_adapter_fenced(
        adapter.desktop_ownership(handle), handle, owner, challenge,
        || adapter.open_desktop_owned(handle, owner, challenge),
    ).await
}
