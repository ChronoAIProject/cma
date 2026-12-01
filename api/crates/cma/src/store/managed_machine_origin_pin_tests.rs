use super::*;
use crate::store::agent_lifecycle_operations::RepositoryAccessPin;
use layer1_public::rest::GitHubRepositoryNeed;
use layer2_core::ids::ServiceId;
use layer2_core::sandbox::{
    InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialSource,
    ServiceConnectionSelection,
};

fn machine_image() -> String {
    format!("registry.example/omarchy@sha256:{}", "a".repeat(64))
}

fn access_pin(
    owner: &str,
    repo_url: &str,
    connection_id: &str,
    requirement: RepositoryCredentialRequirement,
    image: &str,
) -> RepositoryAccessPin {
    RepositoryAccessPin {
        owner: owner.into(),
        repository: repo_url.into(),
        commit: "c".repeat(40),
        runtime_image: image.into(),
        connection: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new(crate::trigger::GITHUB_SERVICE),
                connection_id: connection_id.into(),
            },
            requirement,
            repository: "example/private-project".into(),
        },
    }
}

fn private_fixture(
    key: &str,
    admitted_behavior: LifecycleBehavior,
    request: serde_json::Value,
    pin: RepositoryAccessPin,
    reconstructed_need: GitHubRepositoryNeed,
) -> (Sandbox, LifecycleRecord) {
    let owner = SubjectId::new("owner");
    let operation_id = "op_machine_private_pin";
    let image = machine_image();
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

    // Mirror preflight_managed_repository's in-memory mutations before create_profiles.
    let mut profile_input = input.clone();
    if profile_input.behavior == LifecycleBehavior::RepositoryChoice {
        profile_input.behavior = LifecycleBehavior::ManagedRepository;
    }
    let repo = profile_input.request.repository.as_mut().unwrap();
    repo.reference = Some(pin.commit.clone());
    repo.operation = Some(reconstructed_need);
    repo.url = format!("https://github.com/{}", pin.connection.repository);
    repo.connection_id = Some(pin.connection.selection.connection_id.clone());

    let content: SandboxProfileContent = crate::agent_lifecycle::canary_sandbox_content(
        &profile_input,
        WorkspaceProfileRef::new(workspace_id, 1),
    )
    .unwrap();
    let reaches = content.nyxid_services.clone();
    let sandbox_id = SandboxId("sbx_machine_private_verify".into());
    let mut sandbox = Sandbox {
        id: sandbox_id.clone(),
        owner: owner.clone(),
        name: "shared-desktop-private".into(),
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
            source: SandboxCredentialSource::ManagedConnection {
                initial: pin.connection.clone(),
            },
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
            reaches,
            sign_in: SandboxSignInState::NotRequired,
        },
        limits: SandboxLimits {
            max_workspaces: 16,
            max_agents_per_workspace: 16,
        },
        lifecycle: Default::default(),
        work: SandboxWorkState::settled("2026-09-05T12:00:00Z".into()),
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
    let row_doc = doc! {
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
        "repository_commit": &pin.commit,
        "repository_access_pin": mongodb::bson::serialize_to_bson(&pin).unwrap(),
        "error": mongodb::bson::Bson::Null,
        "lease_expires_at": now,
        "lease_token": "lease-1",
        "attempts": 1_i32,
        "created_at": now,
        "updated_at": now,
        "document_schema_version": crate::store::schema::DOCUMENT_SCHEMA_VERSION,
    };
    let row: LifecycleRecord = mongodb::bson::deserialize_from_document(row_doc).unwrap();
    (sandbox, row)
}

#[test]
fn verify_creation_accepts_private_machine_with_access_pin_and_no_initial_message() {
    let repo_url = "https://github.com/example/private-project";
    let image = machine_image();

    // 1. URL-only RepositoryChoice -> private fallback with NO initial_message.
    let read_pin = access_pin(
        "owner",
        repo_url,
        "conn-default",
        RepositoryCredentialRequirement::PrivateRepositoryRead,
        &image,
    );
    let (choice_sandbox, choice_row) = private_fixture(
        "machine-private-no-msg",
        LifecycleBehavior::RepositoryChoice,
        json!({
            "name": "Private Shared Desktop",
            "machine_included": true,
            "repository": {"url": repo_url},
        }),
        read_pin.clone(),
        GitHubRepositoryNeed::PrivateRepositoryRead,
    );
    assert!(choice_row.input.request.initial_message.is_none());
    assert!(choice_sandbox
        .profile
        .content
        .nyxid_services
        .iter()
        .any(|service| service.as_str() == "api-github"));
    verify_creation(&choice_sandbox, &choice_row).unwrap();

    // 2. ManagedRepository with explicit connection_id (operation: None) and NO initial_message.
    let (conn_sandbox, conn_row) = private_fixture(
        "machine-managed-conn-no-msg",
        LifecycleBehavior::ManagedRepository,
        json!({
            "name": "Selected Conn Shared Desktop",
            "machine_included": true,
            "repository": {"url": repo_url, "connection_id": "conn-default"},
        }),
        read_pin.clone(),
        GitHubRepositoryNeed::PrivateRepositoryRead,
    );
    verify_creation(&conn_sandbox, &conn_row).unwrap();

    // 3. ManagedRepository with explicit public_repository_write operation and NO initial_message.
    let write_pin = access_pin(
        "owner",
        repo_url,
        "conn-write",
        RepositoryCredentialRequirement::PublicRepositoryWrite,
        &image,
    );
    let (write_sandbox, write_row) = private_fixture(
        "machine-managed-write-no-msg",
        LifecycleBehavior::ManagedRepository,
        json!({
            "name": "Write Shared Desktop",
            "machine_included": true,
            "repository": {
                "url": repo_url,
                "connection_id": "conn-write",
                "operation": "public_repository_write",
            },
        }),
        write_pin,
        GitHubRepositoryNeed::PublicRepositoryWrite,
    );
    verify_creation(&write_sandbox, &write_row).unwrap();

    // 4. RepositoryChoice private fallback WITH initial_message also passes.
    let (with_msg_sandbox, with_msg_row) = private_fixture(
        "machine-private-with-msg",
        LifecycleBehavior::RepositoryChoice,
        json!({
            "name": "Private Shared Desktop Task",
            "machine_included": true,
            "initial_message": "Inspect the private repo",
            "repository": {"url": repo_url},
        }),
        read_pin,
        GitHubRepositoryNeed::PrivateRepositoryRead,
    );
    verify_creation(&with_msg_sandbox, &with_msg_row).unwrap();

    // 5. Public Shared Desktop with NO initial_message omits api-github and passes.
    let (public_no_msg_sandbox, public_no_msg_row) = fixture(
        "machine-public-no-msg",
        LifecycleBehavior::RepositoryChoice,
        LifecycleBehavior::PublicRepository,
        json!({
            "name": "Public Shared Desktop",
            "machine_included": true,
            "repository": {"url": "https://github.com/example/project"},
        }),
        Some(PublicRepositoryPin {
            url: "https://github.com/example/project".into(),
            commit: "a".repeat(40),
        }),
    );
    verify_creation(&public_no_msg_sandbox, &public_no_msg_row).unwrap();
}

#[test]
fn verify_creation_refuses_tampered_or_mixed_repository_access_pins() {
    let repo_url = "https://github.com/example/private-project";
    let image = machine_image();
    let pin = access_pin(
        "owner",
        repo_url,
        "conn-default",
        RepositoryCredentialRequirement::PrivateRepositoryRead,
        &image,
    );
    let (base_sandbox, base_row) = private_fixture(
        "machine-tamper-base",
        LifecycleBehavior::RepositoryChoice,
        json!({
            "name": "Private Shared Desktop",
            "machine_included": true,
            "repository": {"url": repo_url},
        }),
        pin,
        GitHubRepositoryNeed::PrivateRepositoryRead,
    );
    verify_creation(&base_sandbox, &base_row).unwrap();

    let mut pending_image_update = base_sandbox.clone();
    pending_image_update
        .hydrate_pending_followup_update(Some(format!(
            "registry.example/omarchy@sha256:{}",
            "b".repeat(64)
        )))
        .unwrap();
    assert!(verify_creation(&pending_image_update, &base_row).is_err());

    // Removing the durable pin must refuse the api-github grant when initial_message is absent.
    let mut no_pin = base_row.clone();
    no_pin.repository_access_pin = None;
    let mut plain_source = base_sandbox.clone();
    plain_source.credential.source = SandboxCredentialSource::Managed;
    assert!(verify_creation(&plain_source, &no_pin).is_err());
    assert!(verify_creation(&base_sandbox, &no_pin).is_err());

    // Mismatched credential source on Sandbox (Managed instead of ManagedConnection).
    assert!(verify_creation(&plain_source, &base_row).is_err());

    // Mixed public_repository + repository_access_pin.
    let mut mixed = base_row.clone();
    mixed.public_repository = Some(PublicRepositoryPin {
        url: repo_url.into(),
        commit: "a".repeat(40),
    });
    assert!(verify_creation(&base_sandbox, &mixed).is_err());

    // Wrong pin owner.
    let mut wrong_owner = base_row.clone();
    wrong_owner.repository_access_pin.as_mut().unwrap().owner = "other".into();
    assert!(verify_creation(&base_sandbox, &wrong_owner).is_err());

    // Wrong pin repository URL.
    let mut wrong_repo = base_row.clone();
    wrong_repo
        .repository_access_pin
        .as_mut()
        .unwrap()
        .repository = "https://github.com/example/other".into();
    assert!(verify_creation(&base_sandbox, &wrong_repo).is_err());

    // Wrong pin runtime_image.
    let mut wrong_image = base_row.clone();
    wrong_image
        .repository_access_pin
        .as_mut()
        .unwrap()
        .runtime_image = format!("registry.example/omarchy@sha256:{}", "f".repeat(64));
    assert!(verify_creation(&base_sandbox, &wrong_image).is_err());

    // Mismatched requirement (PublicRepositoryWrite when request had operation: None).
    let mut wrong_req = base_row.clone();
    wrong_req
        .repository_access_pin
        .as_mut()
        .unwrap()
        .connection
        .requirement = RepositoryCredentialRequirement::PublicRepositoryWrite;
    let mut wrong_req_sandbox = base_sandbox.clone();
    wrong_req_sandbox.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: wrong_req
            .repository_access_pin
            .as_ref()
            .unwrap()
            .connection
            .clone(),
    };
    assert!(verify_creation(&wrong_req_sandbox, &wrong_req).is_err());

    // Wrong service in pin selection.
    let mut wrong_service = base_row.clone();
    wrong_service
        .repository_access_pin
        .as_mut()
        .unwrap()
        .connection
        .selection
        .service = ServiceId::new("other-service");
    let mut wrong_service_sandbox = base_sandbox.clone();
    wrong_service_sandbox.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: wrong_service
            .repository_access_pin
            .as_ref()
            .unwrap()
            .connection
            .clone(),
    };
    assert!(verify_creation(&wrong_service_sandbox, &wrong_service).is_err());

    // Missing or mismatched repository_commit.
    let mut missing_commit = base_row.clone();
    missing_commit.repository_commit = None;
    assert!(verify_creation(&base_sandbox, &missing_commit).is_err());
    let mut wrong_commit = base_row.clone();
    wrong_commit.repository_commit = Some("d".repeat(40));
    assert!(verify_creation(&base_sandbox, &wrong_commit).is_err());

    // Mismatched explicit connection_id on request.
    let mut wrong_conn = base_row.clone();
    wrong_conn
        .input
        .request
        .repository
        .as_mut()
        .unwrap()
        .connection_id = Some("conn-other".into());
    assert!(verify_creation(&base_sandbox, &wrong_conn).is_err());

    // PublicRepository behavior cannot carry a repository_access_pin.
    let mut wrong_behavior = base_row;
    wrong_behavior.input.behavior = LifecycleBehavior::PublicRepository;
    assert!(verify_creation(&base_sandbox, &wrong_behavior).is_err());
}
