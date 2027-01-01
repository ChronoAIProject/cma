use std::future::Future;

use cma_runtime_wire::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, SANDBOX_OWNER_HEADER,
};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_runtime_wire::wire::v4::RuntimeIdentity;

use super::sandbox_owner_policy::{
    sandbox_owner_identity_matches, sandbox_owner_scope_matches, SandboxOwnerIdentity,
};

#[derive(Debug)]
pub enum SandboxOwnerError {
    Revoked,
    Invalid(WireValueError),
}

impl From<WireValueError> for SandboxOwnerError {
    // formal: no decision — Retain the original Wire refusal.
    fn from(error: WireValueError) -> Self {
        Self::Invalid(error)
    }
}

type Result<T> = std::result::Result<T, SandboxOwnerError>;

// formal: no decision — Borrow the actual handle and all four receiver identity fields.
fn identity<'a>(handle: &'a RuntimeHandle, runtime: &'a RuntimeIdentity) -> SandboxOwnerIdentity<'a> {
    SandboxOwnerIdentity {
        handle: handle.as_str(),
        sandbox: &runtime.sandbox_id,
        generation: runtime.generation,
        home: &runtime.home_identity,
        boot: &runtime.boot_id,
    }
}

struct AcknowledgedSandboxOwner {
    handle: RuntimeHandle,
    acknowledgement: SandboxOwnerAcknowledgement,
}

tokio::task_local! {
    static SANDBOX_OWNER: AcknowledgedSandboxOwner;
}

/// Run a Sandbox effect using the acknowledgement from the selected receiver.
// formal: blocked — Scope the unchanged acknowledgement to this task. | Tokio task-local and caller future | Retain the exact handle and acknowledgement for the original effect. | hosted::sandbox_owner::tests::slotless_owner_header_keeps_the_acknowledged_handle_and_generation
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
// formal: blocked — Read the actual task-local owner scope. | Tokio task-local | Use sandbox_owner_scope_matches on presence and the original handle. | hosted::sandbox_owner::tests::slotless_owner_header_keeps_the_acknowledged_handle_and_generation
pub fn has_sandbox_owner_scope(handle: &RuntimeHandle) -> bool {
    SANDBOX_OWNER
        .try_with(|scope| sandbox_owner_scope_matches(handle.as_str(), Some(scope.handle.as_str())))
        .unwrap_or_else(|_| sandbox_owner_scope_matches(handle.as_str(), None))
}

/// The acknowledged Sandbox owner for this exact handle and runtime, if scoped.
#[doc(hidden)]
// formal: blocked — Qualify the scope before exposing an acknowledged owner. | Tokio task-local and Wire owner validation | Apply sandbox_owner_identity_matches to the original five fields before validating the token. | hosted::sandbox_owner::tests::slotless_owner_header_keeps_the_acknowledged_handle_and_generation
pub fn matching_sandbox_owner(
    handle: &RuntimeHandle,
    runtime: &RuntimeIdentity,
) -> Result<Option<SandboxTransportOwner>> {
    SANDBOX_OWNER
        .try_with(|scope| {
            let owner = &scope.acknowledgement.owner;
            if !sandbox_owner_identity_matches(
                identity(&scope.handle, &owner.runtime),
                identity(handle, runtime),
            ) {
                return Err(SandboxOwnerError::Revoked);
            }
            owner.validate()?;
            Ok(owner.clone())
        })
        .ok()
        .transpose()
}

// formal: blocked — Encode a qualified owner in the original sensitive header. | Wire owner encoder and HTTP HeaderValue | Propagate invalid ownership and return no header for absent scope. | hosted::sandbox_owner::tests::slotless_owner_header_keeps_the_acknowledged_handle_and_generation
pub fn sandbox_owner_header(
    handle: &RuntimeHandle,
    runtime: &RuntimeIdentity,
) -> Result<Option<(&'static str, http::HeaderValue)>> {
    matching_sandbox_owner(handle, runtime)?
        .map(|owner| {
            let mut header = http::HeaderValue::from_str(&owner.header()?)
                .map_err(|_| SandboxOwnerError::Revoked)?;
            header.set_sensitive(true);
            Ok((SANDBOX_OWNER_HEADER, header))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_runtime_wire::owner_protocol::OWNER_PROTOCOL_VERSION;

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
                Err(SandboxOwnerError::Revoked)
            ));
            let mut successor = runtime.clone();
            successor.generation += 1;
            assert!(matches!(
                sandbox_owner_header(&handle, &successor),
                Err(SandboxOwnerError::Revoked)
            ));
            let mut replaced = runtime.clone();
            replaced.boot_id = "boot-2".into();
            assert!(matches!(
                matching_sandbox_owner(&handle, &replaced),
                Err(SandboxOwnerError::Revoked)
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
                Err(SandboxOwnerError::Invalid(WireValueError::Rejected(message))) if message == "invalid Sandbox transport ownership token"
            ));
        })
        .await;
    }
}
