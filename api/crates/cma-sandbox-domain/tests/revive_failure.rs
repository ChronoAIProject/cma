use cma_sandbox_domain::revive::SandboxReviveFailureClass::{
    ProvisioningFailed, RestoreFailed, RuntimeLost,
};

#[test]
fn revive_failures_keep_the_original_class_and_detail() {
    let detail = "échec 界\n";
    for (class, tag) in [
        (RestoreFailed, "restore_failed"),
        (ProvisioningFailed, "provisioning_failed"),
        (RuntimeLost, "runtime_lost"),
    ] {
        assert_eq!(class.as_str(), tag);
        assert_eq!(serde_json::to_string(&class).unwrap(), format!("\"{tag}\""));
        let failure = class.typed_failure(detail);
        assert_eq!(failure.class, tag);
        assert_eq!(failure.detail, detail);
    }
}
