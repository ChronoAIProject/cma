use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
use crate::sandbox::runtime_update_test_support::native;
use crate::sandbox::{Sandbox, SandboxHome, SandboxStatus, TypedFailure};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

fn policy() -> HomeVolumePolicy {
    HomeVolumePolicy {
        mode: Default::default(),
        storage_class: "storage".into(),
        capacity_gib: 64,
        template_name: "empty".into(),
        template_generation: "seed-generation".into(),
    }
}

fn failed_with_undispatched_home() -> Sandbox {
    let mut value = sandbox();
    value.status = SandboxStatus::Failed;
    value.runtime = None;
    value.failure = Some(TypedFailure {
        class: "sandbox_create_refused".into(),
        detail: "Sandbox creation did not complete".into(),
    });
    let mut home = SandboxHome::reserve(&value.id, policy()).unwrap();
    home.released = true;
    value.lifecycle.home = Some(Box::new(home));
    value
}

#[test]
fn undispatched_released_home_allowed_only_on_failed_without_runtime_or_storage() {
    let base = failed_with_undispatched_home();
    base.validate().unwrap();

    // Bound receipt on a Failed sandbox cannot mark home released.
    let mut bound = base.clone();
    let home = bound.lifecycle.home.as_mut().unwrap();
    home.receipt = Some(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-bound".into(),
        storage_generation: "gen-1".into(),
    });
    assert!(bound.validate().is_err());

    // Native pool reservation on a Failed sandbox cannot mark home released.
    let mut native_failed = native();
    native_failed.status = SandboxStatus::Failed;
    native_failed.runtime = None;
    native_failed.failure = Some(TypedFailure {
        class: "sandbox_create_refused".into(),
        detail: "Sandbox creation did not complete".into(),
    });
    let home = native_failed.lifecycle.home.as_mut().unwrap();
    home.receipt = None;
    home.released = true;
    home.native_pool.as_mut().unwrap().cleaned = true;
    assert!(native_failed.validate().is_err());

    // Non-Failed/non-Retiring/non-Retired statuses still reject released=true.
    let mut provisioning = base.clone();
    provisioning.status = SandboxStatus::Provisioning;
    provisioning.failure = None;
    assert!(provisioning.validate().is_err());

    // Retired still requires released=true.
    let mut retired = base;
    retired.status = SandboxStatus::Retired;
    retired.failure = None;
    retired.retired_at = Some(NOW.into());
    retired.validate().unwrap();
    retired.lifecycle.home.as_mut().unwrap().released = false;
    assert!(retired.validate().is_err());
}
