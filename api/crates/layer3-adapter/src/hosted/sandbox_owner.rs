use std::future::Future;

use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, SANDBOX_OWNER_HEADER,
};
use crate::wire::v4::RuntimeIdentity;
use crate::{AdapterError, RuntimeHandle};

struct AcknowledgedSandboxOwner {
    handle: RuntimeHandle,
    acknowledgement: SandboxOwnerAcknowledgement,
}

tokio::task_local! {
    static SANDBOX_OWNER: AcknowledgedSandboxOwner;
}

/// Run a Sandbox effect using the acknowledgement from the selected receiver.
pub async fn with_acknowledged_sandbox_owner<F: Future>(
    handle: &RuntimeHandle,
    acknowledgement: &SandboxOwnerAcknowledgement,
    effect: F,
) -> F::Output {
    SANDBOX_OWNER
        .scope(
            AcknowledgedSandboxOwner {
                handle: handle.clone(),
                acknowledgement: acknowledgement.clone(),
            },
            effect,
        )
        .await
}

/// Keep the receiver's warm connection available while its effect runs.
pub(super) fn has_sandbox_owner_scope(handle: &RuntimeHandle) -> bool {
    SANDBOX_OWNER
        .try_with(|scope| &scope.handle == handle)
        .unwrap_or(false)
}

/// The acknowledged Sandbox owner for this exact handle and runtime, if scoped.
#[doc(hidden)]
pub fn matching_sandbox_owner(
    handle: &RuntimeHandle,
    runtime: &RuntimeIdentity,
) -> crate::Result<Option<SandboxTransportOwner>> {
    SANDBOX_OWNER
        .try_with(|scope| {
            let owner = &scope.acknowledgement.owner;
            if &scope.handle != handle || &owner.runtime != runtime {
                return Err(AdapterError::AccessRevoked);
            }
            owner.validate()?;
            Ok(owner.clone())
        })
        .ok()
        .transpose()
}

pub(super) fn sandbox_owner_header(
    handle: &RuntimeHandle,
    runtime: &RuntimeIdentity,
) -> crate::Result<Option<(&'static str, http::HeaderValue)>> {
    matching_sandbox_owner(handle, runtime)?
        .map(|owner| {
            let mut header = http::HeaderValue::from_str(&owner.header()?)
                .map_err(|_| AdapterError::AccessRevoked)?;
            header.set_sensitive(true);
            Ok((SANDBOX_OWNER_HEADER, header))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_protocol::OWNER_PROTOCOL_VERSION;

    #[tokio::test]
    async fn slotless_owner_header_keeps_the_acknowledged_handle_and_generation() {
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
        with_acknowledged_sandbox_owner(&handle, &acknowledgement, async {
            assert!(has_sandbox_owner_scope(&handle));
            assert!(!has_sandbox_owner_scope(&RuntimeHandle::new("runtime-2")));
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
            assert!(matches!(
                sandbox_owner_header(&RuntimeHandle::new("runtime-2"), &runtime),
                Err(AdapterError::AccessRevoked)
            ));
            let mut successor = runtime.clone();
            successor.generation += 1;
            assert!(matches!(
                sandbox_owner_header(&handle, &successor),
                Err(AdapterError::AccessRevoked)
            ));
            let mut replaced = runtime.clone();
            replaced.boot_id = "boot-2".into();
            assert!(matches!(
                matching_sandbox_owner(&handle, &replaced),
                Err(AdapterError::AccessRevoked)
            ));
        })
        .await;
        assert!(!has_sandbox_owner_scope(&handle));
        assert!(sandbox_owner_header(&handle, &runtime).unwrap().is_none());
        assert!(matching_sandbox_owner(&handle, &runtime).unwrap().is_none());

        let mut malformed = acknowledgement.clone();
        malformed.owner.epoch = 0;
        with_acknowledged_sandbox_owner(&handle, &malformed, async {
            assert!(matches!(
                matching_sandbox_owner(&handle, &runtime),
                Err(AdapterError::Rejected(message)) if message == "invalid Sandbox transport ownership token"
            ));
        })
        .await;
    }
}
