//! Fixed, content-free categories for provider identity proof failures.
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::RuntimeObservation;

use crate::hosted_identity_policy::{
    hosted_identity_label, hosted_runtime_mismatch, HostedRuntimeIdentity,
};

pub struct ProviderIdentityRef<'a> {
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub image_sha256: &'a str,
    pub spec_fingerprint: &'a str,
    pub runtime_contract: &'a str,
}

// formal: core — Borrow the complete provider identity and return the checked first failure category. | hosted_identity_policy::hosted_runtime_mismatch
pub fn exact_identity_predicate(
    observation: &RuntimeObservation<RuntimeHandle>,
    handle: &RuntimeHandle,
    expected: ProviderIdentityRef<'_>,
) -> Option<&'static str> {
    hosted_runtime_mismatch(
        HostedRuntimeIdentity {
            handle: observation.handle.as_str(),
            sandbox: &observation.sandbox_id,
            generation: observation.generation,
            image: &observation.image_sha256,
            spec: &observation.spec_fingerprint,
            contract: &observation.runtime_contract,
        },
        HostedRuntimeIdentity {
            handle: handle.as_str(),
            sandbox: expected.sandbox_id,
            generation: expected.generation,
            image: expected.image_sha256,
            spec: expected.spec_fingerprint,
            contract: expected.runtime_contract,
        },
        &observation.lifecycle,
    )
    .map(hosted_identity_label)
}

// formal: no decision — Emit the original diagnostic and pass its fixed message to the caller's error constructor.
pub fn identity_rejection<E>(predicate: &'static str, rejected: impl FnOnce(String) -> E) -> E {
    tracing::warn!(
        target: "layer3_adapter::hosted::adapter::runtime_identity",
        predicate,
        "provider runtime identity proof failed"
    );
    rejected("provider did not prove the exact running runtime identity".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
    use cma_sandbox_contract::runtime::RuntimeLifecycle;

    fn call(
        observation: &RuntimeObservation<RuntimeHandle>,
        handle: &RuntimeHandle,
        expected: &ProviderIdentityRef<'_>,
    ) -> Option<&'static str> {
        exact_identity_predicate(
            observation,
            handle,
            ProviderIdentityRef {
                sandbox_id: expected.sandbox_id,
                generation: expected.generation,
                image_sha256: expected.image_sha256,
                spec_fingerprint: expected.spec_fingerprint,
                runtime_contract: expected.runtime_contract,
            },
        )
    }

    fn expected() -> ProviderIdentityRef<'static> {
        ProviderIdentityRef {
            sandbox_id: "sandbox",
            generation: 3,
            image_sha256: "fixture-image",
            spec_fingerprint: "fixture-spec",
            runtime_contract: RUNTIME_CONTRACT_VERSION,
        }
    }

    #[test]
    fn identity_predicate_reports_only_fixed_categories() {
        let expected = expected();
        let handle = RuntimeHandle::new("runtime");
        let observation = RuntimeObservation {
            sandbox_id: expected.sandbox_id.to_owned(),
            generation: expected.generation,
            handle: handle.clone(),
            image_sha256: expected.image_sha256.to_owned(),
            spec_fingerprint: expected.spec_fingerprint.to_owned(),
            runtime_contract: expected.runtime_contract.to_owned(),
            lifecycle: RuntimeLifecycle {
                state: "running".into(),
                reason: None,
            },
        };
        assert_eq!(call(&observation, &handle, &expected), None);
        let mut changed = observation;
        changed.generation = 4;
        assert_eq!(call(&changed, &handle, &expected), Some("generation"));
    }
}
