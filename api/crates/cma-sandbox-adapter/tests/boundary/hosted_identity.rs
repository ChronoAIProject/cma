use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_adapter::adapter_runtime_identity::{
    exact_identity_predicate, ProviderIdentityRef,
};
use cma_sandbox_contract::runtime::{RuntimeLifecycle, RuntimeObservation};

#[test]
fn hosted_runtime_identity_preserves_every_category() {
    let handle = RuntimeHandle::new("runtime");
    let expected = || ProviderIdentityRef {
        sandbox_id: "sandbox",
        generation: 3,
        image_sha256: "image",
        spec_fingerprint: "spec",
        runtime_contract: "4",
    };
    let reference = RuntimeObservation {
        handle: handle.clone(),
        sandbox_id: "sandbox".into(),
        generation: 3,
        image_sha256: "image".into(),
        spec_fingerprint: "spec".into(),
        runtime_contract: "4".into(),
        lifecycle: RuntimeLifecycle {
            state: "RuNnInG".into(),
            reason: Some("readiness confirmed".into()),
        },
    };
    assert_eq!(
        exact_identity_predicate(&reference, &handle, &expected()),
        None
    );

    let mut observed = reference;
    observed.lifecycle.state = "pending".into();
    observed.runtime_contract = "wrong".into();
    observed.spec_fingerprint = "wrong".into();
    observed.image_sha256 = "wrong".into();
    observed.generation = 4;
    observed.sandbox_id = "wrong".into();
    observed.handle = RuntimeHandle::new("another");
    assert_eq!(
        exact_identity_predicate(&observed, &handle, &expected()),
        Some("handle")
    );
    observed.handle = handle.clone();
    assert_eq!(
        exact_identity_predicate(&observed, &handle, &expected()),
        Some("sandbox")
    );
    observed.sandbox_id = "sandbox".into();
    assert_eq!(
        exact_identity_predicate(&observed, &handle, &expected()),
        Some("generation")
    );
    observed.generation = 3;
    assert_eq!(
        exact_identity_predicate(&observed, &handle, &expected()),
        Some("image")
    );
    observed.image_sha256 = "image".into();
    assert_eq!(
        exact_identity_predicate(&observed, &handle, &expected()),
        Some("spec")
    );
    observed.spec_fingerprint = "spec".into();
    assert_eq!(
        exact_identity_predicate(&observed, &handle, &expected()),
        Some("contract")
    );
    observed.runtime_contract = "4".into();
    assert_eq!(
        exact_identity_predicate(&observed, &handle, &expected()),
        Some("lifecycle")
    );
}
