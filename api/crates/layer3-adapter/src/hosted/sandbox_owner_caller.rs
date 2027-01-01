use cma_sandbox_adapter::sandbox_owner::{self, SandboxOwnerError};

use crate::owner_protocol::SandboxTransportOwner;
use crate::wire::v4::RuntimeIdentity;
use crate::{AdapterError, RuntimeHandle};

pub use sandbox_owner::with_acknowledged_sandbox_owner;
pub(super) use sandbox_owner::has_sandbox_owner_scope;

// formal: blocked — Preserve the original acknowledgement and scope mismatch. | Sandbox Adapter task-local owner validation | Forward the returned owner or exact typed refusal. | hosted::provider_transport_prepared_owner_tests
#[doc(hidden)]
pub fn matching_sandbox_owner(
    handle: &RuntimeHandle,
    runtime: &RuntimeIdentity,
) -> crate::Result<Option<SandboxTransportOwner>> {
    sandbox_owner::matching_sandbox_owner(handle, runtime).map_err(owner_error)
}

// formal: blocked — Preserve the original optional sensitive header. | Sandbox Adapter task-local and HTTP header | Forward the bound header and keep revoked distinct from invalid. | hosted::provider_transport_prepared_owner_tests
pub(super) fn sandbox_owner_header(
    handle: &RuntimeHandle,
    runtime: &RuntimeIdentity,
) -> crate::Result<Option<(&'static str, http::HeaderValue)>> {
    sandbox_owner::sandbox_owner_header(handle, runtime).map_err(owner_error)
}

// formal: no decision — Map each complete typed failure to its original adapter variant.
fn owner_error(error: SandboxOwnerError) -> AdapterError {
    match error {
        SandboxOwnerError::Revoked => AdapterError::AccessRevoked,
        SandboxOwnerError::Invalid(error) => error.into(),
    }
}
