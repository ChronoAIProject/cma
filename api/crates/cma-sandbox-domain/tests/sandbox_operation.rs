use cma_sandbox_domain::lease::MajorOpKind::*;
use cma_sandbox_domain::sandbox_operation::operation_owns_work;
use cma_sandbox_domain::status::SandboxStatus::*;

#[test]
fn only_current_lifecycle_keeps_the_matching_operation() {
    let statuses = [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Retiring,
        Failed,
        Retired,
    ];
    let kinds = [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        CreateWorkspace,
        RemoveWorkspace,
        StartAgent,
        Turn,
        StopAgent,
        RestartAgent,
        DeleteAgent,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ];
    let accepted = [
        (Provisioning, ClaimPreparedSandbox),
        (Provisioning, ProvisionSandbox),
        (Pausing, PauseSandbox),
        (Reviving, ReviveSandbox),
        (Rotating, UpdateSandboxImage),
        (Retiring, RetireSandbox),
    ];
    for status in statuses {
        for kind in kinds {
            assert_eq!(
                operation_owns_work(status, kind),
                accepted.contains(&(status, kind))
            );
        }
    }
}

#[test]
fn provider_plan_requires_object_size_and_native_quiescence() {
    use cma_sandbox_domain::sandbox_operation::{
        provider_plan_bytes, provider_plan_inputs, provider_plan_matches, provider_plan_object,
    };
    use cma_sandbox_domain::unpublished_recovery_records::SandboxUnpublishedRecoveryProof;

    assert!(!provider_plan_object(None));
    assert!(!provider_plan_object(Some(0)));
    assert!(provider_plan_object(Some(1)));
    assert!(provider_plan_bytes(&vec![0; 65536]));
    assert!(!provider_plan_bytes(&vec![0; 65537]));
    assert!(provider_plan_inputs(false, &1, "digest").is_none());
    assert_eq!(provider_plan_inputs(true, &1, "digest"), Some((&1, "digest")));
    assert!(provider_plan_matches("abc", "abc"));
    assert!(!provider_plan_matches("abc", "ABC"));

    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&serde_json::json!([])).is_err());
    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&serde_json::json!({})).is_err());
    let plan = |size| serde_json::json!({"x": "a".repeat(size)});
    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan(65528)).is_ok());
    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan(65529)).is_err());
}

#[test]
fn recovery_requires_the_exact_allocation_and_original_fence() {
    use cma_sandbox_domain::lease::ActiveOpLease;
    use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
    use cma_sandbox_domain::sandbox_operation::{observed_recovery_valid, reserved_recovery_valid};

    let previous = ActiveOpLease::successor(None, "revive".into(), ReviveSandbox, "worker".into(), 1).unwrap();
    let current = ActiveOpLease::successor(Some(&previous), "rotate".into(), UpdateSandboxImage, "worker".into(), 2).unwrap();
    let reservation = SandboxRuntimeProvisionReservation { operation_id: "revive".into(), generation: 4 };
    assert!(observed_recovery_valid::<u8, u8>(Some(4), None, None, true, &[], 3, 4, None));
    assert!(!observed_recovery_valid::<u8, u8>(Some(4), Some(&reservation), None, true, &[], 3, 4, None));
    assert!(!observed_recovery_valid::<u8, u8>(Some(3), None, None, true, &[], 3, 4, None));
    assert!(!observed_recovery_valid::<u8, u8>(Some(4), None, None, true, &[], 3, 5, None));
    let admitted = |prior, reservation, generation| reserved_recovery_valid::<u8, u8>(
        reservation, prior, Some(&current), None, true, &[], 3, generation, None,
    );
    assert!(admitted(Some(&previous), Some(&reservation), 4));
    assert!(!admitted(Some(&previous), None, 4));
    assert!(!admitted(None, Some(&reservation), 4));
    assert!(!admitted(Some(&previous), Some(&reservation), 5));
    let wrong = SandboxRuntimeProvisionReservation { operation_id: "other".into(), generation: 4 };
    assert!(!admitted(Some(&previous), Some(&wrong), 4));
}

#[test]
fn generic_recovery_saves_preserve_original_authority() {
    use cma_sandbox_domain::sandbox_operation::{
        recovery_save, recovery_record_fields, recovery_record_retained, recovery_receipt_preserved, RecoveryRecord,
    };
    use cma_sandbox_domain::unpublished_recovery_records::SandboxUnpublishedRecoveryQuiescence;
    use cma_types::{SandboxId, SandboxProfileId, SubjectId};

    let sandbox = SandboxId("sandbox".into());
    let owner = SubjectId("owner".into());
    let profile = SandboxProfileId("profile".into());
    let receipt = SandboxUnpublishedRecoveryQuiescence {
        operation_id: "rotate".into(), runtime_id: "runtime".into(), runtime_generation: 3,
        home_identity: "home".into(), boot_id: None, provider_plan_sha256: "digest".into(),
        runtime_process_absent: true, conversations: vec![], completed_at: "now".into(),
    };
    let original = RecoveryRecord {
        operation: "rotate", admitted: "now", sandbox: &sandbox, owner: &owner, profile: &profile,
        revision: 1, digest: "profile", agents: &[], predecessor: None, proved_sandbox: &sandbox,
        runtime: "runtime", generation: 3, reservation: None, observed: None, home: "home",
        boot: None, absent: true, requires_quiescence: true, plan: &1u64, plan_digest: "digest",
        conversations: &[], receipt: None,
    };
    let with_receipt = RecoveryRecord { receipt: Some(&receipt), ..original };
    let changed = RecoveryRecord { plan: &2, ..original };
    let newer = RecoveryRecord { generation: 4, ..original };
    assert!(recovery_receipt_preserved(Some(&receipt), Some(&receipt)));
    assert!(!recovery_receipt_preserved(Some(&receipt), None));
    assert!(recovery_record_fields(&original, &with_receipt));
    assert!(!recovery_record_fields(&original, &newer));
    assert!(recovery_record_retained(&original, &with_receipt, u64::eq));
    assert!(!recovery_record_retained(&with_receipt, &original, u64::eq));
    assert!(!recovery_record_retained(&original, &changed, u64::eq));
    let save = |status, next| recovery_save(
        status, Some(&original), next, None, None, true, true, u64::eq,
    );
    assert!(save(Active, Some(&original)).is_ok());
    assert!(save(Active, Some(&with_receipt)).is_err());
    assert!(save(Active, Some(&changed)).is_err());
    assert!(save(Active, None).is_err());
    assert!(save(Retired, None).is_ok());
    assert!(save(Retiring, Some(&changed)).is_err());

    let before_plan = serde_json::json!({
        "inspection": {"steps": [{"method": "graceful", "evidence": [1, 2]}]}
    });
    let mut changed_plan = before_plan.clone();
    changed_plan["inspection"]["steps"][0]["evidence"][1] = serde_json::json!(3);
    let before_json = RecoveryRecord {
        operation: "rotate", admitted: "now", sandbox: &sandbox, owner: &owner, profile: &profile,
        revision: 1, digest: "profile", agents: &[], predecessor: None, proved_sandbox: &sandbox,
        runtime: "runtime", generation: 3, reservation: None, observed: None, home: "home",
        boot: None, absent: true, requires_quiescence: true, plan: &before_plan,
        plan_digest: "digest", conversations: &[], receipt: None,
    };
    let changed_json = RecoveryRecord { plan: &changed_plan, ..before_json };
    assert_eq!(before_json.plan_digest, changed_json.plan_digest);
    assert!(recovery_save(
        Active, Some(&before_json), Some(&before_json), None, None, true, true, serde_json::Value::eq,
    ).is_ok());
    assert!(recovery_save(
        Active, Some(&before_json), Some(&changed_json), None, None, true, true, serde_json::Value::eq,
    ).is_err());
}

#[test]
fn recovery_receipt_codec_preserves_the_retained_conversation_and_shape() {
    use cma_sandbox_domain::unpublished_recovery_records::SandboxUnpublishedRecoveryQuiescence;
    use serde_json::json;

    let native = json!({
        "operation_id": "rotate",
        "runtime_id": "runtime",
        "runtime_generation": 3,
        "home_identity": "home",
        "boot_id": null,
        "provider_plan_sha256": "a".repeat(64),
        "runtime_process_absent": true,
        "conversations": [{
            "agent_id": "agent",
            "conversation_id": "conversation",
            "history_sha256": "b".repeat(64)
        }],
        "completed_at": "2026-01-02T03:04:05Z"
    });
    let receipt: SandboxUnpublishedRecoveryQuiescence =
        serde_json::from_value(native.clone()).unwrap();
    assert_eq!(serde_json::to_value(receipt).unwrap(), native);

    let mut extra_receipt = native.clone();
    extra_receipt["unexpected"] = json!(true);
    assert!(serde_json::from_value::<SandboxUnpublishedRecoveryQuiescence>(extra_receipt).is_err());
    let mut extra_conversation = native;
    extra_conversation["conversations"][0]["unexpected"] = json!(true);
    assert!(serde_json::from_value::<SandboxUnpublishedRecoveryQuiescence>(extra_conversation).is_err());
}

#[test]
fn receipt_requires_the_original_runtime_and_valid_completion() {
    use cma_sandbox_domain::runtime_binding::RuntimeBinding;
    use cma_sandbox_domain::sandbox_operation::{recovery_binding_matches, recovery_quiescence_state};
    use cma_sandbox_domain::sandbox_operation::recovery_receipt_header;
    use cma_sandbox_domain::unpublished_recovery_records::SandboxUnpublishedRecoveryQuiescence;

    let receipt = SandboxUnpublishedRecoveryQuiescence {
        operation_id: "rotate".into(), runtime_id: "runtime".into(), runtime_generation: 3,
        home_identity: "home".into(), boot_id: Some("boot".into()), provider_plan_sha256: "digest".into(),
        runtime_process_absent: true, conversations: vec![], completed_at: "1970-01-01T00:00:01Z".into(),
    };
    let runtime = RuntimeBinding {
        runtime_id: "runtime".into(), runtime_version: "version".into(),
        bound_at: "now".into(), provision_generation: Some(3), boot_id: Some("boot".into()),
    };
    assert!(recovery_binding_matches(Some(&runtime), "runtime", 3, Some("boot")));
    assert!(recovery_binding_matches(Some(&runtime), "runtime", 3, None));
    assert!(!recovery_binding_matches(Some(&runtime), "runtime", 3, Some("wrong")));
    assert!(!recovery_binding_matches(Some(&runtime), "runtime", 2, None));
    assert!(recovery_quiescence_state(1, None, None, Some(&runtime), None, 4, 3, None));
    assert!(!recovery_quiescence_state(1, None, None, Some(&runtime), None, 4, 3, Some("boot")));
    assert!(recovery_quiescence_state(1, Some(&receipt), None, Some(&runtime), None, 4, 3, Some("boot")));
    assert!(!recovery_quiescence_state(2, Some(&receipt), None, Some(&runtime), None, 4, 3, Some("boot")));
    let header = |receipt: &SandboxUnpublishedRecoveryQuiescence, boot: Option<&str>| {
        recovery_receipt_header(receipt, "rotate", "runtime", 3, "home", boot, "digest")
    };
    assert!(header(&receipt, Some("boot")));
    assert!(!header(&receipt, None));
    assert!(!header(&receipt, Some("wrong")));
    let invalid = SandboxUnpublishedRecoveryQuiescence { completed_at: "invalid".into(), ..receipt };
    assert!(!header(&invalid, Some("boot")));
    assert!(!recovery_quiescence_state(0, Some(&invalid), None, Some(&runtime), None, 3, 3, Some("boot")));
}

#[test]
fn recovery_conversations_are_exact_and_order_independent() {
    use cma_sandbox_domain::rotation_records::SandboxRotationAgentIdentity;
    use cma_sandbox_domain::sandbox_operation::recovery_agent_members;
    use cma_sandbox_domain::sandbox_operation::{
        recovery_conversation_index, recovery_pairs_covered,
        recovery_receipt_members, recovery_unique_pairs,
    };
    use cma_sandbox_domain::unpublished_recovery_records::SandboxRecoveryConversationProof;
    use cma_types::AgentId;

    let proof = |agent: &str, conversation: &str, digest: String| SandboxRecoveryConversationProof {
        agent_id: AgentId(agent.into()), conversation_id: conversation.into(), history_sha256: digest,
    };
    let member = |agent: &str, conversation: &str| SandboxRotationAgentIdentity {
        agent_id: AgentId(agent.into()), workspace_id: cma_types::WorkspaceId("workspace".into()),
        worktree_id: cma_types::WorktreeId("worktree".into()), conversation_id: conversation.into(),
    };
    let one = proof("one", "first", "a".repeat(64));
    let two = proof("two", "second", "b".repeat(64));
    let actual = [two.clone(), one.clone()];
    assert_eq!(recovery_conversation_index(&actual, &one.agent_id, &one.conversation_id), Some(1));
    assert!(recovery_unique_pairs(&actual));
    assert!(recovery_pairs_covered(std::slice::from_ref(&one), &actual));
    assert!(recovery_agent_members(&actual, &[member("one", "first"), member("two", "second")]));
    assert!(!recovery_agent_members(&actual, &[member("wrong", "first"), member("two", "second")]));
    assert!(recovery_receipt_members(&[one.clone(), two], &actual));
    assert!(!recovery_receipt_members(std::slice::from_ref(&one), &actual));
    let duplicate = [one.clone(), one.clone()];
    assert!(!recovery_unique_pairs(&duplicate));
    assert!(recovery_receipt_members(&duplicate, std::slice::from_ref(&one)));
    assert!(!recovery_receipt_members(&duplicate, &duplicate));
    let invalid = proof("one", "first", "A".repeat(64));
    assert!(!recovery_receipt_members(std::slice::from_ref(&one), &[invalid]));
}

#[test]
fn recovery_requires_the_exact_profile_and_home() {
    use cma_sandbox_domain::home_recovery_records::SandboxHomeRecovery;
    use cma_sandbox_domain::lease::ActiveOpLease;
    use cma_sandbox_domain::sandbox_operation::{
        recovery_update_operation, recovery_identity_home, recovery_source_header,
    };
    use cma_sandbox_domain::unpublished_recovery_records::SandboxRecoveryConversationProof;
    use cma_types::{AgentId, SandboxId, SandboxProfileId, SubjectId};

    let operation = ActiveOpLease::successor(None, "rotate".into(), UpdateSandboxImage, "worker".into(), 1).unwrap();
    let revive = ActiveOpLease::successor(None, "revive".into(), ReviveSandbox, "worker".into(), 1).unwrap();
    let sandbox = SandboxId("sandbox".into());
    let owner = SubjectId("owner".into());
    let profile = SandboxProfileId("profile".into());
    let home = SandboxHomeRecovery { home_identity: "home".into(), source_generation: 3, resume_pause: None };
    assert_eq!(recovery_update_operation(Some(&operation)), Some(&operation));
    assert_eq!(recovery_update_operation(Some(&revive)), None);
    assert_eq!(recovery_update_operation(None), None);
    let select = |revision, digest| recovery_identity_home(
        &sandbox, &owner, &profile, 1, "digest", Some(&home), &sandbox, &owner, &profile, revision, digest,
    );
    assert_eq!(select(1, "digest"), Some(&home));
    assert_eq!(select(2, "digest"), None);
    assert_eq!(select(1, "other"), None);
    let proof = SandboxRecoveryConversationProof {
        agent_id: AgentId("agent".into()), conversation_id: "conversation".into(), history_sha256: "hash".into(),
    };
    let header = |boot, absent, conversations| recovery_source_header(
        &operation, "rotate", &sandbox, &sandbox, &home, 3, "home", boot, absent, conversations,
    );
    assert!(header(None, true, &[]));
    assert!(!header(None, false, &[]));
    assert!(!header(None, true, std::slice::from_ref(&proof)));
    assert!(header(Some("boot"), false, std::slice::from_ref(&proof)));
}

#[test]
fn recovery_receipt_scan_at_the_supported_agent_limit() {
    use std::hint::black_box;
    use std::time::Instant;

    use cma_sandbox_domain::rotation_records::SandboxRotationIdentity;
    use cma_sandbox_domain::unpublished_recovery_records::{
        SandboxRecoveryConversationProof, SandboxUnpublishedRecoveryProof,
        SandboxUnpublishedRecoveryQuiescence, SandboxUnpublishedRecoveryState,
    };
    use cma_types::{AgentId, SandboxId, SandboxProfileId, SubjectId};

    // A valid Sandbox admits at most 16 workspaces of 16 live Agents.
    const LIMIT: usize = 16 * 16;
    const SAMPLES: u32 = 32;
    let prefix = "r".repeat(508);
    let sandbox = SandboxId("sandbox".into());
    let recovery = SandboxUnpublishedRecoveryState {
        operation_id: "rotate".into(),
        admitted_at: "2026-01-02T03:04:05Z".into(),
        identity: SandboxRotationIdentity {
            sandbox_id: sandbox.clone(),
            owner: SubjectId::new("owner"),
            profile_id: SandboxProfileId("profile".into()),
            profile_revision: 1,
            profile_digest: "b".repeat(64),
            agents: vec![],
        },
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: sandbox,
            runtime_id: "runtime".into(),
            runtime_generation: 3,
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: "home".into(),
            boot_id: Some("c".repeat(32)),
            runtime_process_absent: false,
            requires_native_quiescence: true,
            provider_plan: serde_json::json!({"inspection": "native"}),
            provider_plan_sha256: "a".repeat(64),
            conversations: (0..LIMIT)
                .map(|index| SandboxRecoveryConversationProof {
                    agent_id: AgentId(format!("agt_fixture_{index:03}")),
                    conversation_id: format!("{prefix}{index:04}"),
                    history_sha256: "c".repeat(64),
                })
                .collect(),
        }),
        quiescence: None,
    };
    let receipt = SandboxUnpublishedRecoveryQuiescence {
        operation_id: recovery.operation_id.clone(),
        runtime_id: recovery.proof.runtime_id.clone(),
        runtime_generation: recovery.proof.runtime_generation,
        home_identity: recovery.proof.home_identity.clone(),
        boot_id: recovery.proof.boot_id.clone(),
        provider_plan_sha256: recovery.proof.provider_plan_sha256.clone(),
        runtime_process_absent: true,
        conversations: recovery.proof.conversations.iter().rev().cloned().collect(),
        completed_at: recovery.admitted_at.clone(),
    };

    let start = Instant::now();
    for _ in 0..SAMPLES {
        assert_eq!(black_box(&recovery).validate_receipt(black_box(&receipt)), Ok(()));
    }
    eprintln!("recovery receipt scan: {LIMIT} rows, {SAMPLES} validations, {:?} mean",
              start.elapsed() / SAMPLES);
}
