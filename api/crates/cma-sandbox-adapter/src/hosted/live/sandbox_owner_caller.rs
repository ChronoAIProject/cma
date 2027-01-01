use crate::sandbox_owner::{self, SandboxOwnerError};

use crate::owner_protocol::SandboxTransportOwner;
use crate::wire::v4::RuntimeIdentity;
use crate::{AdapterError, RuntimeHandle};

pub(super) use sandbox_owner::has_sandbox_owner_scope;
pub use sandbox_owner::with_acknowledged_sandbox_owner;

#[doc(hidden)]
// formal: blocked — Preserve the original acknowledgement and scope mismatch. | Sandbox Adapter task-local owner validation | Forward the returned owner or exact typed refusal. | hosted::live::sandbox_owner::tests::owner_wrapper_keeps_the_original_scope_and_refusals
pub fn matching_sandbox_owner(
    handle: &RuntimeHandle,
    runtime: &RuntimeIdentity,
) -> crate::Result<Option<SandboxTransportOwner>> {
    sandbox_owner::matching_sandbox_owner(handle, runtime).map_err(owner_error)
}

// formal: blocked — Preserve the original optional sensitive header. | Sandbox Adapter task-local and HTTP header | Forward the bound header and keep revoked distinct from invalid. | hosted::live::sandbox_owner::tests::owner_wrapper_keeps_the_original_scope_and_refusals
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_protocol::{
        OWNER_PROTOCOL_VERSION, SANDBOX_OWNER_HEADER, SandboxOwnerAcknowledgement,
    };

    #[tokio::test]
    async fn owner_wrapper_keeps_the_original_scope_and_refusals() {
        let handle = RuntimeHandle::new("runtime-1");
        let runtime = RuntimeIdentity {
            sandbox_id: "sandbox-1".into(),
            generation: 4,
            home_identity: "a".repeat(43),
            boot_id: "boot-1".into(),
        };
        let acknowledgement = SandboxOwnerAcknowledgement {
            owner: SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: runtime.clone(),
                instance_id: "member-1".into(),
                epoch: 3,
            },
        };
        assert!(matching_sandbox_owner(&handle, &runtime).unwrap().is_none());
        assert!(sandbox_owner_header(&handle, &runtime).unwrap().is_none());
        with_acknowledged_sandbox_owner(&handle, &acknowledgement, async {
            assert_eq!(
                matching_sandbox_owner(&handle, &runtime).unwrap().as_ref(),
                Some(&acknowledgement.owner)
            );
            let (name, header) = sandbox_owner_header(&handle, &runtime).unwrap().unwrap();
            assert_eq!(name, SANDBOX_OWNER_HEADER);
            assert!(header.is_sensitive());
            assert_eq!(
                SandboxTransportOwner::from_header(header.to_str().unwrap()).unwrap(),
                acknowledgement.owner
            );
            let mut replaced = runtime.clone();
            replaced.boot_id = "boot-2".into();
            assert!(matches!(
                matching_sandbox_owner(&handle, &replaced),
                Err(AdapterError::AccessRevoked)
            ));
            assert!(matches!(
                sandbox_owner_header(&RuntimeHandle::new("runtime-2"), &runtime),
                Err(AdapterError::AccessRevoked)
            ));
        })
        .await;
        assert!(matching_sandbox_owner(&handle, &runtime).unwrap().is_none());
        let mut malformed = acknowledgement.clone();
        malformed.owner.epoch = 0;
        with_acknowledged_sandbox_owner(&handle, &malformed, async {
            assert!(matches!(matching_sandbox_owner(&handle, &runtime), Err(AdapterError::Rejected(message)) if message == "invalid Sandbox transport ownership token"));
        }).await;
    }
}
