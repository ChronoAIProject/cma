use layer2_core::sandbox::store::{InactivityPauseCause, RuntimeMigrationClearance};
use layer2_core::sandbox::{
    RuntimeMigrationIdentity, SandboxCustomRuntimeMigration, SandboxCustomRuntimeOrigin,
};
use layer2_core::{SandboxProfileId, SubjectId};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    RetainedStartupPolicyPredecessor,
};

use super::*;

const AT: &str = "2026-12-31T00:00:00Z";
const SANDBOX: &str = "sbx_credit_projection";

fn rotation(expected_runtime_version: &str) -> SandboxImageRotationRequest {
    SandboxImageRotationRequest {
        sandbox_id: SandboxId(SANDBOX.into()),
        requested_at: AT.into(),
        expected_runtime_version: expected_runtime_version.into(),
    }
}

fn migration_basis() -> RuntimeMigrationAdmissionBasis {
    let home = HomeVolumeRequest {
        volume_id: "volume".into(),
        sandbox_id: SANDBOX.into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "profile".into(),
            capacity_gib: 1,
            template_name: "home".into(),
            template_generation: "1".into(),
        },
        scope: None,
    };
    let receipt = HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.volume_id.clone(),
        request_sha256: home.computed_sha256(),
        storage_reference: "storage".into(),
        storage_generation: "1".into(),
    };

    RuntimeMigrationAdmissionBasis {
        authority_id: "authority".into(),
        policy_id: "policy".into(),
        request_key: "request".into(),
        identity: RuntimeMigrationIdentity {
            sandbox_id: SandboxId(SANDBOX.into()),
            owner: SubjectId("owner".into()),
            revision: 1,
            profile_id: SandboxProfileId("profile".into()),
            profile_revision: 2,
            profile_digest: "profile-digest".into(),
            home: HomeVolumeAttachment {
                request: home,
                receipt,
            },
            runtime: None,
            effective_image: "current-image".into(),
        },
        authority_issued_at_ms: 0,
        authority_expires_at_ms: 30_000,
        approved_target: "basis-image".into(),
        source_runtime: None,
        clearance: RuntimeMigrationClearance::Paused,
        admitted_at: AT.into(),
        previous_request_keys: Vec::new(),
        earlier_admissions: Vec::new(),
    }
}

fn retained_request() -> RetainedRuntimeTransitionRequest {
    RetainedRuntimeTransitionRequest {
        sandbox_id: SandboxId(SANDBOX.into()),
        owner: SubjectId("owner".into()),
        expected_revision: 1,
        grant_id: "grant".into(),
        policy_revision: 2,
        predecessor: RetainedStartupPolicyPredecessor {
            uid: "source-uid".into(),
            resource_version: "7".into(),
            request_sha256: "source-request".into(),
            home_identity: "source-home".into(),
            image: "source-image".into(),
            generation: 1,
            journal_recovery: false,
        },
        target_image: "retained-image".into(),
        target_config_digest: "retained-config".into(),
        journal_recovery: true,
    }
}

#[test]
fn maintenance_image_projection_preserves_each_request_variant_and_target() {
    let inactivity = MaintenanceRequest::Inactivity(SandboxInactivityPauseRequest {
        sandbox_id: SandboxId(SANDBOX.into()),
        requested_at: AT.into(),
        pause_after_seconds: 900,
        auto_pause_enabled: true,
        expected_policy_revision: None,
        cause: InactivityPauseCause::Inactivity,
    });
    assert!(matches!(
        inactivity.maintenance_image(),
        MaintenanceImage::Inactivity
    ));

    let rotation = MaintenanceRequest::Rotation(rotation("rotation-image"));
    assert!(matches!(
        rotation.maintenance_image(),
        MaintenanceImage::Rotation("rotation-image")
    ));

    let basis = migration_basis();
    let fleet = MaintenanceRequest::FleetRotation(
        SandboxImageRotationRequest {
            sandbox_id: SandboxId(SANDBOX.into()),
            requested_at: AT.into(),
            expected_runtime_version: "fleet-image".into(),
        },
        Box::new(basis.clone()),
    );
    assert!(matches!(
        fleet.maintenance_image(),
        MaintenanceImage::FleetRotation("fleet-image")
    ));

    let identity = &basis.identity;
    let custom = MaintenanceRequest::Custom(Box::new(SandboxCustomRuntimeMigrationAdmission {
        migration: SandboxCustomRuntimeMigration {
            request_key: basis.request_key.clone(),
            expected_revision: identity.revision,
            expected_image: "previous-image".into(),
            target_image: "custom-image".into(),
            origin: SandboxCustomRuntimeOrigin {
                sandbox_id: identity.sandbox_id.clone(),
                owner: identity.owner.clone(),
                profile_id: identity.profile_id.clone(),
                profile_revision: identity.profile_revision,
                profile_digest: identity.profile_digest.clone(),
                profile_image: "profile-image".into(),
                home: identity.home.clone(),
            },
        },
        expected_current_revision: identity.revision,
        basis,
        restart_failed: false,
    }));
    assert!(matches!(
        custom.maintenance_image(),
        MaintenanceImage::Custom("custom-image")
    ));

    let retained = MaintenanceRequest::RetainedTransition {
        request: Box::new(retained_request()),
        requested_at: AT.into(),
        credit: None,
    };
    assert!(matches!(
        retained.maintenance_image(),
        MaintenanceImage::RetainedTransition
    ));

    let abort = MaintenanceRequest::RetainedTransitionAbort {
        receipt: Box::new(RetainedRuntimeTransition {
            request: retained_request(),
            successor_generation: 2,
            operation_id: "operation".into(),
        }),
        requested_at: AT.into(),
    };
    assert!(matches!(
        abort.maintenance_image(),
        MaintenanceImage::RetainedTransitionAbort
    ));

    assert_eq!(inactivity.image_update_target(), None);
    assert_eq!(rotation.image_update_target(), Some("rotation-image"));
    assert_eq!(fleet.image_update_target(), Some("fleet-image"));
    assert_eq!(custom.image_update_target(), Some("custom-image"));
    assert_eq!(retained.image_update_target(), None);
    assert_eq!(abort.image_update_target(), None);
}
