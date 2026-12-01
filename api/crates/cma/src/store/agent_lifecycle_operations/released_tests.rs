use super::*;
use crate::store::{PublicRepositoryPin, RepositoryAccessPin};
use layer2_core::ids::{SandboxId, SandboxProfileId, ServiceId, SubjectId};
use layer2_core::profiles::{
    content_digest, AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialState,
    SandboxLimits, SandboxSignInState, ServiceConnectionSelection,
};
use mongodb::bson::{spec::BinarySubtype, Binary, DateTime};
use serde_json::json;

const NOW: &str = "2026-09-05T00:00:00Z";

fn digest_image(label: &str, fill: char) -> String {
    format!(
        "registry.example/{label}@sha256:{}",
        fill.to_string().repeat(64)
    )
}

fn plain_sandbox(owner: &str, key: &str, operation_id: &str) -> Sandbox {
    let owner = SubjectId::new(owner);
    let profile_id =
        private_sandbox_profile_id(&owner, &format!("agent-manager:{key}:sandbox")).unwrap();
    let content = SandboxProfileContent {
        runtime_image: None,
        cpu_millis: 2_000,
        memory_mib: 4_096,
        nyxid_services: vec![],
        agent_provider: AgentProvider::Codex,
        model_access: ModelAccess::ChronoaiManaged,
        max_workspaces: 16,
        max_agents_per_workspace: 16,
        workspace_profiles: vec![],
        software_install_commands: vec![],
        environment_variables: vec![],
    };
    let mut sandbox = Sandbox {
        id: SandboxId("sbx_repo_qualified".into()),
        owner,
        name: "repo-qualified".into(),
        origin: SandboxOrigin::Lifecycle {
            operation_id: operation_id.into(),
        },
        profile: SandboxProfileSnapshot {
            id: profile_id,
            revision: 1,
            digest: content_digest(&content).unwrap(),
            always_on: None,
            content,
        },
        status: SandboxStatus::Provisioning,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            key_generation: 0,
            delivered: false,
            current: None,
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
        work: crate::store::agent_access_fixtures::sandbox("release").work,
        revision: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        last_activity_at: NOW.into(),
        retired_at: None,
        purge_after: None,
    };
    let at = i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    sandbox.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "fixture-provision".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-manager".into(),
        at,
    ));
    sandbox.validate().unwrap();
    sandbox
}

fn operation(
    owner: &str,
    key: &str,
    behavior: LifecycleBehavior,
    request: serde_json::Value,
    resolved_image: Option<String>,
    released_lane: Option<ReleasedLane>,
) -> LifecycleRecord {
    let input = super::super::LifecycleInput {
        behavior,
        managed_agent_instructions: None,
        setup_message: None,
        request: serde_json::from_value(request).unwrap(),
        resolved_image,
        capacity: Some(layer3_adapter::SandboxCapacity {
            cpu_millis: 2_000,
            memory_mib: 4_096,
        }),
        sandbox_availability: Default::default(),
        capabilities: vec![],
        actor: None,
    };
    let now = DateTime::now();
    let mut row = doc! {
        "_id": "op_repo_qualified",
        "owner": owner,
        "key": key,
        "fingerprint": Binary { subtype: BinarySubtype::Generic, bytes: vec![1; 32] },
        "input": mongodb::bson::serialize_to_bson(&input).unwrap(),
        "status": "running",
        "phase": "sandbox_ready",
        "events": [],
        "sandbox_id": mongodb::bson::Bson::Null,
        "agent_id": mongodb::bson::Bson::Null,
        "error": mongodb::bson::Bson::Null,
        "lease_expires_at": now,
        "lease_token": "lease-1",
        "attempts": 1_i32,
        "created_at": now,
        "updated_at": now,
        "document_schema_version": schema::DOCUMENT_SCHEMA_VERSION,
    };
    if let Some(lane) = released_lane {
        row.insert(
            "released_lane",
            mongodb::bson::serialize_to_bson(&lane).unwrap(),
        );
    }
    mongodb::bson::deserialize_from_document(row).unwrap()
}

fn access_pin(owner: &str, repo_url: &str, image: &str) -> RepositoryAccessPin {
    RepositoryAccessPin {
        owner: owner.into(),
        repository: repo_url.into(),
        commit: "a".repeat(40),
        runtime_image: image.into(),
        connection: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new(crate::trigger::GITHUB_SERVICE),
                connection_id: "conn-1".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "example/private".into(),
        },
    }
}

#[test]
fn unpinned_repository_agent_preserves_qualified_digest_for_first_allocation() {
    let qualified = digest_image("agent", 'a');
    let repo_url = "https://github.com/example/project";
    let sandbox = plain_sandbox("owner", "repo-public", "op_repo_qualified");
    assert_eq!(sandbox.managed_runtime_lane(), Some(ReleasedLane::Agent));

    let mut row = operation(
        "owner",
        "repo-public",
        LifecycleBehavior::RepositoryChoice,
        json!({
            "name": "Repo Agent",
            "initial_message": "Inspect the repo",
            "repository": {"url": repo_url}
        }),
        Some(qualified.clone()),
        Some(ReleasedLane::Agent),
    );
    row.public_repository = Some(PublicRepositoryPin {
        url: repo_url.into(),
        commit: "a".repeat(40),
    });
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &row, true).unwrap(),
        ReleaseDecision::Authorized(ReleasedLane::Agent, qualified.clone())
    );
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &row, false).unwrap(),
        ReleaseDecision::Authorized(ReleasedLane::Agent, qualified.clone())
    );

    // Pre-marker operation without released_lane still checks served history when lanes exist.
    row.released_lane = None;
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &row, true).unwrap(),
        ReleaseDecision::NeedsServedCheck(ReleasedLane::Agent, qualified.clone())
    );
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &row, false).unwrap(),
        ReleaseDecision::Authorized(ReleasedLane::Agent, qualified.clone())
    );

    // Private fallback on RepositoryChoice retains resolved_image alongside its matching access pin.
    let private_url = "https://github.com/example/private";
    let mut private_row = operation(
        "owner",
        "repo-public",
        LifecycleBehavior::RepositoryChoice,
        json!({
            "name": "Private Repo Agent",
            "repository": {"url": private_url}
        }),
        Some(qualified.clone()),
        Some(ReleasedLane::Agent),
    );
    private_row.repository_access_pin = Some(access_pin("owner", private_url, &qualified));
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &private_row, true).unwrap(),
        ReleaseDecision::Authorized(ReleasedLane::Agent, qualified.clone())
    );

    // ManagedRepository without resolved_image preserves the pinned qualified digest.
    let mut managed_row = operation(
        "owner",
        "repo-public",
        LifecycleBehavior::ManagedRepository,
        json!({
            "name": "Managed Repo Agent",
            "repository": {"url": private_url, "connection_id": "conn-1"}
        }),
        None,
        None,
    );
    managed_row.repository_access_pin = Some(access_pin("owner", private_url, &qualified));
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &managed_row, true).unwrap(),
        ReleaseDecision::NeedsServedCheck(ReleasedLane::Agent, qualified.clone())
    );
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &managed_row, false).unwrap(),
        ReleaseDecision::Authorized(ReleasedLane::Agent, qualified)
    );
}

#[test]
fn unpinned_release_ignores_non_repository_and_post_provisioning_and_refuses_tampering() {
    let qualified = digest_image("agent", 'a');
    let other = digest_image("agent", 'b');
    let private_url = "https://github.com/example/private";
    let sandbox = plain_sandbox("owner", "repo-guard", "op_repo_qualified");

    // Plain prompt-only Agent without repository qualification follows the current lane.
    let plain_row = operation(
        "owner",
        "repo-guard",
        LifecycleBehavior::PromptRepository,
        json!({"name": "Plain Agent"}),
        None,
        None,
    );
    assert_eq!(
        resolve_unpinned_agent_release(&sandbox, &plain_row, true).unwrap(),
        ReleaseDecision::None
    );

    // Once past initial Provisioning (e.g. revival or update), never pin back to creation digest.
    let valid_row = operation(
        "owner",
        "repo-guard",
        LifecycleBehavior::RepositoryChoice,
        json!({"name": "Repo Agent", "repository": {"url": private_url}}),
        Some(qualified.clone()),
        Some(ReleasedLane::Agent),
    );
    let mut active = sandbox.clone();
    active.status = SandboxStatus::Active;
    assert_eq!(
        resolve_unpinned_agent_release(&active, &valid_row, true).unwrap(),
        ReleaseDecision::None
    );
    let mut rollback = sandbox.clone();
    let mut lease = sandbox.operation_lease().unwrap().clone();
    lease.phase = OpExecPhase::FencingRollback;
    rollback.hydrate_operation_lease(Some(lease));
    assert_eq!(
        resolve_unpinned_agent_release(&rollback, &valid_row, true).unwrap(),
        ReleaseDecision::None
    );

    // Mixed public + access pins are corrupt.
    let mut mixed = valid_row.clone();
    mixed.public_repository = Some(PublicRepositoryPin {
        url: private_url.into(),
        commit: "a".repeat(40),
    });
    mixed.repository_access_pin = Some(access_pin("owner", private_url, &qualified));
    assert!(resolve_unpinned_agent_release(&sandbox, &mixed, true).is_err());

    // Pin runtime image mismatch against resolved_image is corrupt.
    let mut mismatched_pin = valid_row.clone();
    mismatched_pin.repository_access_pin = Some(access_pin("owner", private_url, &other));
    assert!(resolve_unpinned_agent_release(&sandbox, &mismatched_pin, true).is_err());

    // Wrong released lane on unpinned Agent Sandbox is corrupt.
    let mut machine_lane = valid_row.clone();
    machine_lane.released_lane = Some(ReleasedLane::Machine);
    assert!(resolve_unpinned_agent_release(&sandbox, &machine_lane, true).is_err());

    // Wrong owner on access pin is corrupt.
    let mut foreign_pin = operation(
        "owner",
        "repo-guard",
        LifecycleBehavior::ManagedRepository,
        json!({"name": "Managed", "repository": {"url": private_url}}),
        None,
        None,
    );
    foreign_pin.repository_access_pin = Some(access_pin("other-owner", private_url, &qualified));
    assert!(resolve_unpinned_agent_release(&sandbox, &foreign_pin, true).is_err());

    // Unrelated Sandbox profile ID cannot inherit a lifecycle operation's admitted image.
    let mut unrelated_profile = sandbox.clone();
    unrelated_profile.profile.id = SandboxProfileId("sbp_unrelated".into());
    assert!(resolve_unpinned_agent_release(&unrelated_profile, &valid_row, true).is_err());
    let mut unrelated_unmarked = valid_row;
    unrelated_unmarked.released_lane = None;
    assert_eq!(
        resolve_unpinned_agent_release(&unrelated_profile, &unrelated_unmarked, true).unwrap(),
        ReleaseDecision::None
    );
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_protects_ordinary_and_frozen_canary_admissions() {
    use super::super::{canary_admission::protects_canary_pool, MongoAgentLifecycleStore};
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_cold_admission_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoAgentLifecycleStore::open(&db).await.unwrap();

    let mut spec = crate::warm_pools::tests::target().plan.spec;
    let mut row = operation(
        "cold-owner",
        "operation-key",
        LifecycleBehavior::default(),
        json!({"name":"cold fixture"}),
        Some(spec.image.uri.clone()),
        None,
    );
    row.id = "a".repeat(32);
    row.input.capacity = Some(layer3_adapter::SandboxCapacity {
        cpu_millis: spec.cpu_millis,
        memory_mib: spec.memory_mib,
    });
    store.operations.insert_one(&row).await.unwrap();
    assert!(protects_cold_pool(&db, &spec).await.unwrap());
    assert!(!protects_canary_pool(&db, &spec).await.unwrap());

    store
        .install_canary_worker_fixture(&mut row, spec.image.clone())
        .await;
    assert!(!protects_cold_pool(&db, &spec).await.unwrap());
    spec.cold_canary = true;
    assert!(protects_canary_pool(&db, &spec).await.unwrap());
    spec.cpu_millis *= 2;
    assert!(!protects_canary_pool(&db, &spec).await.unwrap());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn standard_same_image_protects_pool_matches_old_and_legacy_without_blocking_new_size() {
    use super::super::MongoAgentLifecycleStore;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_std_protects_pool_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoAgentLifecycleStore::open(&db).await.unwrap();
    let image = digest_image("agent", 'a');
    let other_image = digest_image("agent", 'b');
    let old_cap = layer3_adapter::SandboxCapacity {
        cpu_millis: 2_000,
        memory_mib: 4_096,
    };
    let new_cap = layer3_adapter::SandboxCapacity {
        cpu_millis: 4_000,
        memory_mib: 8_192,
    };
    let insert_row = async |id: &str,
                            behavior: LifecycleBehavior,
                            request: serde_json::Value,
                            resolved_image: Option<String>,
                            capacity: Option<layer3_adapter::SandboxCapacity>,
                            pin_image: Option<&str>| {
        let mut row = operation("owner", id, behavior, request, resolved_image, None);
        row.id = id.into();
        row.input.capacity = capacity;
        row.repository_access_pin =
            pin_image.map(|uri| access_pin("owner", "https://github.com/example/private", uri));
        store.operations.insert_one(&row).await.unwrap();
    };

    // New-size Standard admissions (plain, desktop, repo), different-image, and Machine admissions do not block.
    insert_row(
        "new-plain",
        LifecycleBehavior::PromptRepository,
        json!({"name": "New plain"}),
        None,
        Some(new_cap),
        None,
    )
    .await;
    insert_row(
        "new-desktop",
        LifecycleBehavior::PromptRepository,
        json!({"name": "New desktop", "desktop": true}),
        Some(image.clone()),
        Some(new_cap),
        None,
    )
    .await;
    insert_row(
        "other-image-old-cap",
        LifecycleBehavior::RepositoryChoice,
        json!({"name": "Other image", "repository": {"url": "https://github.com/example/private"}}),
        Some(other_image.clone()),
        Some(old_cap),
        Some(&other_image),
    )
    .await;
    insert_row(
        "machine-old-cap",
        LifecycleBehavior::PromptRepository,
        json!({"name": "Machine", "machine_included": true}),
        Some(image.clone()),
        Some(old_cap),
        None,
    )
    .await;
    assert!(!protects_pool(&db, false, &image, Some(old_cap))
        .await
        .unwrap());

    // Each matching-size or unpinned legacy Standard admission protects the old-size pool.
    for (id, behavior, request, resolved, capacity, pin) in [
        (
            "old-plain",
            LifecycleBehavior::PromptRepository,
            json!({"name": "Old plain"}),
            None,
            Some(old_cap),
            None,
        ),
        (
            "old-desktop",
            LifecycleBehavior::PromptRepository,
            json!({"name": "Old desktop", "desktop": true}),
            Some(image.clone()),
            Some(old_cap),
            None,
        ),
        (
            "old-repo-pin",
            LifecycleBehavior::ManagedRepository,
            json!({"name": "Old repo", "repository": {"url": "https://github.com/example/private"}}),
            None,
            Some(old_cap),
            Some(image.as_str()),
        ),
        (
            "legacy-none-cap",
            LifecycleBehavior::Legacy,
            json!({"name": "Legacy unpinned"}),
            None,
            None,
            None,
        ),
        (
            "legacy-zero-cap",
            LifecycleBehavior::PromptRepository,
            json!({"name": "Zero cap", "desktop": true}),
            Some(image.clone()),
            Some(layer3_adapter::SandboxCapacity {
                cpu_millis: 0,
                memory_mib: 4_096,
            }),
            None,
        ),
    ] {
        insert_row(id, behavior, request, resolved, capacity, pin).await;
        assert!(
            protects_pool(&db, false, &image, Some(old_cap))
                .await
                .unwrap(),
            "{id} must protect same-image old-size Standard pool"
        );
        store.operations.delete_one(doc! {"_id": id}).await.unwrap();
    }

    assert!(!protects_pool(&db, false, &image, Some(old_cap))
        .await
        .unwrap());
    db.drop().await.unwrap();
}
