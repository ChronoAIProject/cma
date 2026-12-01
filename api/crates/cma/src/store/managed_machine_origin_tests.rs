use super::*;
use crate::store::agent_lifecycle_operations::{LifecycleInput, PublicRepositoryPin};
use layer2_core::ids::{SandboxId, SubjectId};
use layer2_core::profiles::{SandboxProfileContent, SandboxProfileSnapshot, WorkspaceProfileRef};
use layer2_core::sandbox::{
    RuntimeBinding, SandboxCredentialAuthority, SandboxCredentialState, SandboxHome, SandboxLimits,
    SandboxNativePool, SandboxSignInState, SandboxWorkState,
};
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin,
    NativePoolPodPolicy, NativePoolSpec,
};
use layer3_adapter::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
    SandboxCapacity, RUNTIME_CONTRACT_LABEL,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, DateTime};
use serde_json::json;
use std::collections::BTreeMap;

const NOW: &str = "2026-09-05T00:00:00Z";

fn machine_home(id: &SandboxId, image: &str) -> SandboxHome {
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "standard-rwo".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(id, policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &["machine-origin-test", "default", "runtime"],
        )
        .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                image: RuntimeImage {
                    uri: image.into(),
                    labels: BTreeMap::from([
                        (RUNTIME_CONTRACT_LABEL.into(), "4".into()),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 2_000,
                memory_mib: 8_192,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "machine-pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin {
            claim,
            sandbox_uid: "sandbox-uid".into(),
            pvc_uid: "pvc-uid".into(),
        })),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "pvc-uid".into(),
    })
    .unwrap();
    home
}

fn fixture(
    key: &str,
    admitted_behavior: LifecycleBehavior,
    profile_behavior: LifecycleBehavior,
    request: serde_json::Value,
    public_repository: Option<PublicRepositoryPin>,
) -> (Sandbox, LifecycleRecord) {
    let owner = SubjectId::new("owner");
    let operation_id = "op_machine_origin";
    let image = format!("registry.example/omarchy@sha256:{}", "a".repeat(64));
    let input = LifecycleInput {
        behavior: admitted_behavior,
        managed_agent_instructions: None,
        setup_message: None,
        request: serde_json::from_value(request).unwrap(),
        resolved_image: Some(image.clone()),
        capacity: Some(SandboxCapacity {
            cpu_millis: 2_000,
            memory_mib: 8_192,
        }),
        sandbox_availability: Default::default(),
        capabilities: vec![],
        actor: None,
    };
    let workspace_id =
        private_workspace_profile_id(&owner, &format!("agent-manager:{key}:workspace")).unwrap();
    let sandbox_profile_id =
        private_sandbox_profile_id(&owner, &format!("agent-manager:{key}:sandbox")).unwrap();
    let mut profile_input = input.clone();
    profile_input.behavior = profile_behavior;
    let content: SandboxProfileContent = crate::agent_lifecycle::canary_sandbox_content(
        &profile_input,
        WorkspaceProfileRef::new(workspace_id, 1),
    )
    .unwrap();
    let sandbox_id = SandboxId("sbx_machine_verify".into());
    let mut sandbox = Sandbox {
        id: sandbox_id.clone(),
        owner: owner.clone(),
        name: "shared-desktop".into(),
        origin: SandboxOrigin::Lifecycle {
            operation_id: operation_id.into(),
        },
        profile: SandboxProfileSnapshot {
            id: sandbox_profile_id,
            revision: 1,
            digest: content_digest(&content).unwrap(),
            always_on: None,
            content,
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: Some(RuntimeBinding {
            runtime_id: "agent-sandbox:member:sandbox-uid".into(),
            runtime_version: image.clone(),
            provision_generation: Some(1),
            boot_id: Some("b".repeat(32)),
            bound_at: NOW.into(),
        }),
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            key_generation: 1,
            delivered: true,
            current: Some(SandboxCredentialAuthority {
                generation: 1,
                provider_key_id: "fixture-key".into(),
                provider_state_version: 1,
                issued_at: NOW.into(),
                expires_at: "2026-09-06T00:00:00Z".into(),
                grant_fingerprint: "a".repeat(64),
            }),
            pending: None,
            revoke_debt: vec![],
            reaches: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        limits: SandboxLimits {
            max_workspaces: 16,
            max_agents_per_workspace: 16,
        },
        lifecycle: Default::default(),
        work: SandboxWorkState::new(
            SandboxWorkStep::WaitForCredentialRotation,
            "2026-09-05T12:00:00Z".into(),
        ),
        revision: 3,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        last_activity_at: NOW.into(),
        retired_at: None,
        purge_after: None,
    };
    sandbox.lifecycle.home = Some(Box::new(machine_home(&sandbox_id, &image)));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.validate().unwrap();

    let now = DateTime::now();
    let mut row_doc = doc! {
        "_id": operation_id,
        "owner": owner.as_str(),
        "key": key,
        "fingerprint": Binary { subtype: BinarySubtype::Generic, bytes: vec![1; 32] },
        "input": mongodb::bson::serialize_to_bson(&input).unwrap(),
        "released_lane": mongodb::bson::serialize_to_bson(&ReleasedLane::Machine).unwrap(),
        "status": "running",
        "phase": "sandbox_ready",
        "events": [],
        "sandbox_id": sandbox.id.as_str(),
        "agent_id": mongodb::bson::Bson::Null,
        "error": mongodb::bson::Bson::Null,
        "lease_expires_at": now,
        "lease_token": "lease-1",
        "attempts": 1_i32,
        "created_at": now,
        "updated_at": now,
        "document_schema_version": crate::store::schema::DOCUMENT_SCHEMA_VERSION,
    };
    if let Some(pin) = public_repository {
        row_doc.insert(
            "public_repository",
            mongodb::bson::serialize_to_bson(&pin).unwrap(),
        );
    }
    let row: LifecycleRecord = mongodb::bson::deserialize_from_document(row_doc).unwrap();
    (sandbox, row)
}

#[test]
fn verify_creation_accepts_repository_choice_public_and_private_machine_sandboxes() {
    let pin = PublicRepositoryPin {
        url: "https://github.com/example/project".into(),
        commit: "a".repeat(40),
    };
    let repo_request = json!({
        "name": "Shared Desktop Repo",
        "machine_included": true,
        "initial_message": "Inspect the repo",
        "repository": {"url": "https://github.com/example/project"},
    });

    // URL-only public repository pinned to PublicRepository omits api-github.
    let (public_sandbox, public_row) = fixture(
        "machine-public-repo",
        LifecycleBehavior::RepositoryChoice,
        LifecycleBehavior::PublicRepository,
        repo_request.clone(),
        Some(pin.clone()),
    );
    assert!(!public_sandbox
        .profile
        .content
        .service_scopes
        .iter()
        .any(|service| service.as_str() == "api-github"));
    verify_creation(&public_sandbox, &public_row).unwrap();

    // URL-only private fallback uses ManagedRepository and keeps api-github.
    let (private_sandbox, private_row) = fixture(
        "machine-private-repo",
        LifecycleBehavior::RepositoryChoice,
        LifecycleBehavior::ManagedRepository,
        repo_request.clone(),
        None,
    );
    assert!(private_sandbox
        .profile
        .content
        .service_scopes
        .iter()
        .any(|service| service.as_str() == "api-github"));
    verify_creation(&private_sandbox, &private_row).unwrap();

    // Missing api-github without a public_repository pin stays refused.
    let (tampered_sandbox, tampered_row) = fixture(
        "machine-tampered",
        LifecycleBehavior::RepositoryChoice,
        LifecycleBehavior::PublicRepository,
        repo_request.clone(),
        None,
    );
    assert!(verify_creation(&tampered_sandbox, &tampered_row).is_err());

    // Mixed public + repository_commit authority stays refused.
    let (mixed_sandbox, mut mixed_row) = fixture(
        "machine-mixed",
        LifecycleBehavior::RepositoryChoice,
        LifecycleBehavior::PublicRepository,
        repo_request,
        Some(pin),
    );
    mixed_row.repository_commit = Some("b".repeat(40));
    assert!(verify_creation(&mixed_sandbox, &mixed_row).is_err());

    // Explicit custom image at the same Machine digest stays refused.
    let (custom_sandbox, custom_row) = fixture(
        "machine-custom",
        LifecycleBehavior::PromptRepository,
        LifecycleBehavior::PromptRepository,
        json!({
            "name": "Custom Machine",
            "machine_included": true,
            "image": {"id": "owner-image"},
        }),
        None,
    );
    assert!(verify_creation(&custom_sandbox, &custom_row).is_err());
}

#[path = "managed_machine_origin_pin_tests.rs"]
mod pin_tests;
