use cma_core_store::legacy_finalization::validate_document;
use layer2_core::{
    ids::{SandboxId, SandboxProfileId, SubjectId},
    profiles::{
        content_digest, AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
    },
    sandbox::{
        Sandbox, SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState,
        SandboxStatus, SandboxWorkState,
    },
};
use mongodb::bson::{doc, Bson, Document};
use serde_json::json;

const NOW: &str = "2026-01-01T00:00:00Z";

fn sandbox(id: &str) -> Sandbox {
    Sandbox {
        id: SandboxId(id.into()),
        owner: SubjectId("owner".into()),
        name: "research".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_test".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Retired,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: vec![],
            key_generation: 1,
            delivered: true,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: Some(NOW.into()),
        purge_after: None,
        revision: 1,
    }
}

fn fixture() -> (Document, Sandbox) {
    let sandbox = sandbox("sbx_retained");
    let mut record = serde_json::to_value(&sandbox).unwrap();
    // This seal covers the historic persisted envelope, including its work state.
    record["work"]["step"] = json!({"kind":"none"});
    let history = json!({
        "schema_version":1,
        "policy":{"schema_version":1,"allocation_id":"allocation", "allocation_sha256":"a".repeat(64),"disposition":"retain","pinned_at_ms":1_700_000_000_000_i64},
        "sandbox_id":sandbox.id.as_str(),"sandbox_created_at":sandbox.created_at,
        "tree_fingerprint":"a".repeat(64),"storage_retention_sha256":"b".repeat(64),
        "reference_count_at_seal":1,"references_sha256_at_seal":"c".repeat(64),
        "reference_ids_at_seal":["chr_retained"],
        "material":{"agent_conversation_sha256":"d".repeat(64),"log_count":0,"log_sha256":"e".repeat(64),"commands":[],"outbox":[],"ancillary":[]},
        "sealed_at":sandbox.retired_at
    });
    let receipt = json!({
        "schema_version":1,"allocation_id":"allocation","allocation_operation_id":"operation",
        "sandbox_sha256":content_digest(&("channel-retirement-finalization-v1",&record)).unwrap(),
        "provider_finality_sha256":"a".repeat(64),"retirement_state_sha256":"b".repeat(64),
        "storage_audit_id":"audit","storage_audit_sha256":"c".repeat(64),
        "history":history,"retired_at":sandbox.retired_at
    });
    let document = doc! {
        "status":SandboxStatus::Retired.as_str(),
        "record":mongodb::bson::serialize_to_document(&record).unwrap(),
        "channel_retirement_finalization":mongodb::bson::serialize_to_bson(&receipt).unwrap(),
        "channel_retirement_finalization_sha256":content_digest(&("channel-retirement-finalization-v1",&receipt)).unwrap(),
        "channel_history_seal":content_digest(&("channel-retained-history-seal-v1",&history)).unwrap(),
    };
    (document, sandbox)
}

#[test]
fn historical_receipt_round_trip_retains_canonical_digests() {
    let (document, sandbox) = fixture();
    assert_eq!(validate_document(&document, &sandbox), Ok(()));
    let mut with_empty_controls = document.clone();
    with_empty_controls
        .get_document_mut("channel_retirement_finalization")
        .unwrap()
        .get_document_mut("history")
        .unwrap()
        .get_document_mut("material")
        .unwrap()
        .insert("controls", Bson::Array(vec![]));
    // Earlier readers omitted empty controls when checking the stored digest.
    assert_eq!(validate_document(&with_empty_controls, &sandbox), Ok(()));
}

#[test]
fn corrupt_or_unsealed_retirement_never_becomes_an_ordinary_sandbox() {
    let (document, sandbox) = fixture();
    for key in [
        "channel_retirement_finalization",
        "channel_retirement_finalization_sha256",
        "channel_history_seal",
    ] {
        let mut broken = document.clone();
        broken.remove(key);
        assert_eq!(validate_document(&broken, &sandbox), Err(()), "{key}");
    }
    let mut wrong_state = document.clone();
    wrong_state.insert("status", SandboxStatus::Active.as_str());
    assert_eq!(validate_document(&wrong_state, &sandbox), Err(()));
    let mut unknown = document.clone();
    unknown
        .get_document_mut("channel_retirement_finalization")
        .unwrap()
        .get_document_mut("history")
        .unwrap()
        .insert("new_authority", true);
    assert_eq!(validate_document(&unknown, &sandbox), Err(()));
    assert_eq!(validate_document(&Document::new(), &sandbox), Ok(()));
}

#[test]
fn retirement_receipt_rejects_changed_digests_and_live_work() {
    let (document, sandbox) = fixture();
    for value in ["A".repeat(64), "a".repeat(63), "z".repeat(64)] {
        for key in [
            "provider_finality_sha256",
            "retirement_state_sha256",
            "storage_audit_sha256",
        ] {
            let mut changed = document.clone();
            let receipt = changed
                .get_document_mut("channel_retirement_finalization")
                .unwrap();
            receipt.insert(key, value.as_str());
            let recomputed =
                content_digest(&("channel-retirement-finalization-v1", &*receipt)).unwrap();
            changed.insert("channel_retirement_finalization_sha256", recomputed);
            assert_eq!(validate_document(&changed, &sandbox), Err(()), "{key}");
        }
    }

    let mut changed = sandbox.clone();
    changed.purge_after = Some(NOW.into());
    assert_eq!(validate_document(&document, &changed), Err(()));
    changed = sandbox.clone();
    changed.retired_at = None;
    assert_eq!(validate_document(&document, &changed), Err(()));
    changed = sandbox.clone();
    changed.created_at = "2025-12-31T00:00:00Z".into();
    assert_eq!(validate_document(&document, &changed), Err(()));
    let mut changed = document.clone();
    let record = changed.get_document_mut("record").unwrap();
    record
        .get_document_mut("work")
        .unwrap()
        .insert("lease", "active");
    let record: serde_json::Value =
        mongodb::bson::deserialize_from_document(record.clone()).unwrap();
    let record_digest = content_digest(&("channel-retirement-finalization-v1", &record)).unwrap();
    let receipt = changed
        .get_document_mut("channel_retirement_finalization")
        .unwrap();
    receipt.insert("sandbox_sha256", record_digest);
    let receipt_digest =
        content_digest(&("channel-retirement-finalization-v1", &*receipt)).unwrap();
    changed.insert("channel_retirement_finalization_sha256", receipt_digest);
    assert_eq!(validate_document(&changed, &sandbox), Err(()));
}

#[test]
fn binding_recovery_keeps_the_first_sandbox_authority() {
    use cma_gateway::binding_store::RecoveryParents;
    use layer2_core::{
        sandbox::{RuntimeBinding, SandboxCredentialAuthority},
        CoreError,
    };

    let original = sandbox("sbx_recovery");
    let mut retained = RecoveryParents::default();
    retained.observe_sandbox(&original).unwrap();

    let mut later_revision = original.clone();
    later_revision.revision = 8;
    retained.observe_sandbox(&later_revision).unwrap();

    let mut changed: [Sandbox; 3] = std::array::from_fn(|_| later_revision.clone());
    changed[0].lifecycle.runtime_generation_high_water = 1;
    changed[1].runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "1".into(),
        provision_generation: None,
        bound_at: NOW.into(),
    });
    changed[2].credential.current = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "key".into(),
        provider_state_version: 1,
        issued_at: NOW.into(),
        expires_at: NOW.into(),
        grant_fingerprint: "fingerprint".into(),
    });
    for candidate in &changed {
        for _ in 0..2 {
            assert!(matches!(
                retained.observe_sandbox(candidate),
                Err(CoreError::InvalidState(reason)) if reason == "binding recovery authority changed or is busy"
            ));
        }
        retained.observe_sandbox(&original).unwrap();
    }
}

#[test]
fn binding_recovery_fences_every_present_sandbox_authority_field() {
    use cma_gateway::binding_store::RecoveryParents;
    use layer2_core::{
        sandbox::{RuntimeBinding, SandboxCredentialAuthority},
        CoreError,
    };

    let mut original = sandbox("sbx_recovery");
    original.runtime = Some(RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "1".into(),
        provision_generation: Some(7),
        bound_at: NOW.into(),
    });
    original.credential.current = Some(SandboxCredentialAuthority {
        generation: 3,
        provider_key_id: "retained".into(),
        provider_state_version: 1,
        issued_at: NOW.into(),
        expires_at: "2026-01-02T00:00:00Z".into(),
        grant_fingerprint: "grant".into(),
    });

    type RuntimeChange = fn(&mut RuntimeBinding);
    let runtime_changes: [(&str, RuntimeChange); 5] = [
        ("boot ID", |runtime| runtime.boot_id = None),
        ("runtime ID", |runtime| runtime.runtime_id = "other".into()),
        ("runtime version", |runtime| {
            runtime.runtime_version = "2".into()
        }),
        ("provision generation", |runtime| {
            runtime.provision_generation = Some(8)
        }),
        ("bound time", |runtime| {
            runtime.bound_at = "2026-01-01T01:00:00Z".into()
        }),
    ];
    type CredentialChange = fn(&mut SandboxCredentialAuthority);
    let credential_changes: [(&str, CredentialChange); 6] = [
        ("generation", |credential| credential.generation = 4),
        ("key ID", |credential| {
            credential.provider_key_id = "other".into()
        }),
        ("state version", |credential| {
            credential.provider_state_version = 2
        }),
        ("issued time", |credential| {
            credential.issued_at = "2026-01-01T01:00:00Z".into()
        }),
        ("expiry time", |credential| {
            credential.expires_at = "2026-01-03T00:00:00Z".into()
        }),
        ("grant fingerprint", |credential| {
            credential.grant_fingerprint = "other".into()
        }),
    ];
    let runtime_candidates = runtime_changes.map(|(field, change)| {
        let mut candidate = original.clone();
        change(candidate.runtime.as_mut().unwrap());
        (field, candidate)
    });
    let credential_candidates = credential_changes.map(|(field, change)| {
        let mut candidate = original.clone();
        change(candidate.credential.current.as_mut().unwrap());
        (field, candidate)
    });

    let mut retained = RecoveryParents::default();
    retained.observe_sandbox(&original).unwrap();
    for (field, candidate) in runtime_candidates.into_iter().chain(credential_candidates) {
        assert!(
            matches!(
                retained.observe_sandbox(&candidate),
                Err(CoreError::InvalidState(reason)) if reason == "binding recovery authority changed or is busy"
            ),
            "changed {field} must be refused"
        );
        retained.observe_sandbox(&original).unwrap();
    }
}

#[test]
fn binding_recovery_keeps_the_first_workspace_authority() {
    use cma_gateway::binding_store::RecoveryParents;
    use layer2_core::{
        ids::{AgentProfileId, WorkspaceId, WorkspaceProfileId},
        profiles::{
            AgentProfileRef, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
        },
        sandbox::{
            Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
        },
        CoreError,
    };

    let original = Workspace {
        id: WorkspaceId("wks_recovery".into()),
        sandbox_id: SandboxId("sbx_recovery".into()),
        owner: SubjectId("owner".into()),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_recovery".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec!["true".into(), "false".into()],
                agent_profiles: vec![
                    AgentProfileRef::new(AgentProfileId("agp_first".into()), 1),
                    AgentProfileRef::new(AgentProfileId("agp_second".into()), 1),
                ],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    };

    let mut retained = RecoveryParents::default();
    retained.observe_workspace(&original).unwrap();

    let mut later_revision = original.clone();
    later_revision.revision = 8;
    retained.observe_workspace(&later_revision).unwrap();

    let mut changed: [Workspace; 14] = std::array::from_fn(|_| later_revision.clone());
    changed[0].origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    changed[1].profile.revision = 2;
    changed[2].path = "/home/cma/other".into();
    changed[3].source = WorkspaceSource::GitRepository {
        url: "https://example.com/repo".into(),
        reference: None,
    };
    changed[4].resolved_commit = Some("c".repeat(40));
    changed[5].profile.id = WorkspaceProfileId("wkp_other".into());
    changed[6].profile.digest = "d".repeat(64);
    changed[7].profile.content.name = "renamed".into();
    changed[8].profile.content.location = WorkspaceLocation::Directory {
        name: "another-directory".into(),
    };
    changed[9]
        .profile
        .content
        .setup_commands
        .push("true".into());
    changed[10]
        .profile
        .content
        .agent_profiles
        .push(AgentProfileRef::new(
            AgentProfileId("agp_fixture".into()),
            1,
        ));
    changed[11].profile.content.setup_commands.swap(0, 1);
    changed[12].profile.content.agent_profiles.swap(0, 1);
    changed[13].profile.content.agent_profiles[0].revision = 2;
    for candidate in &changed {
        assert!(matches!(
            retained.observe_workspace(candidate),
            Err(CoreError::InvalidState(reason)) if reason == "binding recovery authority changed or is busy"
        ));
        retained.observe_workspace(&original).unwrap();
    }
}
