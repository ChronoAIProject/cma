use cma_runtime_wire::home_volume::{HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope};
use cma_sandbox_contract::home_finality::*;

#[test]
fn home_provision_validation_preserves_first_refusal_and_original_scope() {
    assert_eq!(
        home_attachment_validation(Err(17u32), "original", "foreign"),
        Err(HomeAttachmentRefusal::Receipt(17))
    );
    assert_eq!(
        home_attachment_validation::<u32>(Ok(()), "original", "foreign"),
        Err(HomeAttachmentRefusal::ForeignSandbox)
    );
    assert_eq!(
        home_attachment_validation::<u32>(Ok(()), "original", "original"),
        Ok(())
    );
    assert_eq!(
        home_provision_validation(HomeProvisionObservation::Scope(Err(17u32))),
        HomeProvisionAction::Refuse(17)
    );
    assert_eq!(
        home_provision_validation::<u32>(HomeProvisionObservation::Scope(Ok(()))),
        HomeProvisionAction::ReadAttachment
    );
    assert_eq!(
        home_provision_validation::<u32>(HomeProvisionObservation::Attachment(Ok(()))),
        HomeProvisionAction::ReadIdentity
    );
    let scope = HomeVolumeScope::from_authority("fixture", &["scope"]).unwrap();
    let foreign = HomeVolumeScope::from_authority("fixture", &["foreign"]).unwrap();
    let digest = "a".repeat(64);
    let observed = |scope_ref, operation, response_digest| HomeProvisionObservation::Identity {
        provider_scope: scope.as_str(),
        request_scope: scope_ref,
        operation,
        resource_version: "1",
        response_digest,
    };
    assert_eq!(
        home_provision_validation::<u32>(observed(Some(foreign.as_str()), "", "")),
        HomeProvisionAction::ForeignScope
    );
    assert_eq!(
        home_provision_validation::<u32>(observed(Some(scope.as_str()), "", &digest)),
        HomeProvisionAction::InvalidIdentity
    );
    assert_eq!(
        home_provision_validation::<u32>(observed(Some(scope.as_str()), "operation", &digest)),
        HomeProvisionAction::Ready
    );
    let mut request = HomeVolumeRequest {
        volume_id: "volume".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 10,
            template_name: "template".into(),
            template_generation: "generation".into(),
        },
        scope: Some(scope.clone()),
    };
    assert!(home_provision_original::<u32>(
        Ok(()),
        ("operation", "operation"),
        &request,
        &request,
        false,
        scope.as_str()
    ));
    assert!(!home_provision_original(
        Err(17u32),
        ("operation", "operation"),
        &request,
        &request,
        false,
        scope.as_str()
    ));
    assert!(!home_provision_original::<u32>(
        Ok(()),
        ("operation", "foreign"),
        &request,
        &request,
        false,
        scope.as_str()
    ));
    assert!(!home_provision_original::<u32>(
        Ok(()),
        ("operation", "operation"),
        &request,
        &request,
        true,
        scope.as_str()
    ));
    let original = request.clone();
    request.policy.capacity_gib += 1;
    assert!(!home_provision_original::<u32>(
        Ok(()),
        ("operation", "operation"),
        &original,
        &request,
        false,
        scope.as_str()
    ));
}
