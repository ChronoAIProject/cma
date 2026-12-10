use std::future::Future;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, SANDBOX_OWNER_HEADER,
};
use crate::wire::v4::RuntimeIdentity;
use crate::{AdapterError, RuntimeHandle};

struct AcknowledgedSandboxOwner {
    handle: RuntimeHandle,
    acknowledgement: SandboxOwnerAcknowledgement,
    refused: Arc<AtomicBool>,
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
    with_tracked_sandbox_owner(handle, acknowledgement, Arc::default(), effect).await
}

/// Share a receiver refusal with every sender using this installation.
pub async fn with_tracked_sandbox_owner<F: Future>(
    handle: &RuntimeHandle,
    acknowledgement: &SandboxOwnerAcknowledgement,
    refused: Arc<AtomicBool>,
    effect: F,
) -> F::Output {
    SANDBOX_OWNER
        .scope(
            AcknowledgedSandboxOwner {
                handle: handle.clone(),
                acknowledgement: acknowledgement.clone(),
                refused,
            },
            effect,
        )
        .await
}

pub(super) fn record_sandbox_owner_refusal() {
    let _ = SANDBOX_OWNER.try_with(|scope| scope.refused.store(true, Ordering::Release));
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
        let refused = Arc::new(AtomicBool::new(false));
        with_tracked_sandbox_owner(&handle, &acknowledgement, refused.clone(), async {
            for (code, expected) in [
                ("mutation_authority_conflict", false),
                ("manager_ownership_stale", true),
            ] {
                let bytes = serde_json::to_vec(&serde_json::json!({
                    "t":"failure", "code": code, "detail":"fixture", "retryable":false
                }))
                .unwrap();
                super::super::provider_http::decode_mutation_failure(
                    http::StatusCode::BAD_REQUEST,
                    &bytes,
                    false,
                    None,
                );
                assert_eq!(refused.load(Ordering::Acquire), expected);
            }
        })
        .await;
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
