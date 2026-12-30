use cma_sandbox_domain::{lifecycle::PendingFollowupUpdate, SandboxModelError};

#[test]
fn pending_target_uses_the_exact_image_and_field_error() {
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let pin = PendingFollowupUpdate::try_from(target.clone()).unwrap();
    assert_eq!(pin.as_str(), target);
    assert_eq!(String::from(pin), target);
    assert_eq!(
        PendingFollowupUpdate::try_from("registry.example/runtime:latest".to_owned()),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.pending_followup_update",
        })
    );
}
