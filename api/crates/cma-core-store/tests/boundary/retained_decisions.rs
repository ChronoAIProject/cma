use cma_core_store::{
    agent_log_segments::{digest, validate_identity, Seal},
    binding_version, cleanup_admission,
    legacy_finalization::validate_document,
    rules, transaction_page,
};
use futures_util::stream;
use layer2_core::{
    ids::{
        AgentCommandId, AgentId, AgentProfileId, SandboxId, SandboxProfileId, SubjectId,
        WorkspaceId, WorktreeId,
    },
    profiles::{
        content_digest, AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess,
        PermissionLevel, SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort,
    },
    sandbox::{
        agent_io::CommandClaim,
        lifecycle::SandboxStatus,
        store::{AgentConversationMutation, SandboxStoreError},
        Agent, AgentLogKind, AgentOperationIntent, AgentOperationRecord, AgentOrigin, AgentStatus,
        AgentWorkState, ConversationState, FirstMessageRecord, QueuedAgentMessage, Sandbox,
        SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState, SandboxWorkState,
    },
};

#[test]
fn cleanup_obligation_requires_an_exact_previous_match() {
    use layer2_core::sandbox::{AgentCleanupDebt, AgentEffect};

    let debt = (0, "operation", "digest");
    let other = (1, "different", "other");
    assert!(!rules::adds_cleanup_obligation(&[], &[]));
    assert!(rules::adds_cleanup_obligation(&[], &[debt]));
    assert!(!rules::adds_cleanup_obligation(
        &[other, debt],
        &[debt, other, debt]
    ));
    for changed in [
        (1, "operation", "digest"),
        (0, "different", "digest"),
        (0, "operation", "other"),
    ] {
        assert!(rules::adds_cleanup_obligation(&[debt], &[debt, changed]));
        assert!(rules::adds_cleanup_obligation(&[debt], &[changed, debt]));
    }
    let retained = AgentCleanupDebt {
        effect: AgentEffect::OpenConversation,
        operation_id: "operation".into(),
        request_sha256: "digest".into(),
    };
    let mut before = agent();
    before.work.cleanup_debt = vec![retained.clone()];
    let mut after = before.clone();
    assert!(!cleanup_admission::adds_obligation(&before, &after));
    after.work.cleanup_debt.push(AgentCleanupDebt {
        effect: AgentEffect::CloseProcess,
        ..retained
    });
    assert!(cleanup_admission::adds_obligation(&before, &after));
}

#[test]
fn manual_startup_delete_requires_both_clear_journals() {
    use cma_sandbox_domain::{
        lease::{ActiveOpLease, MajorOpKind},
        status::{WorkspaceStatus, WorktreeStatus},
    };
    use rules::{manual_startup_delete_allowed, ManualStartupEvidence, StartupOrigin};

    let mut lease =
        ActiveOpLease::successor(None, "startup".into(), MajorOpKind::StartAgent, "unclaimed".into(), 1)
            .unwrap();
    lease.lease_until_ms = 1;
    let eligible = ManualStartupEvidence {
        origin: StartupOrigin::Manual,
        agent_status: AgentStatus::Starting,
        workspace_status: WorkspaceStatus::Removing,
        worktree_status: WorktreeStatus::Creating,
        agent: "agent",
        worktree_agent: Some("agent"),
        receipt_count: 0,
        cleanup_debt_count: 0,
        resolved_skills: false,
        warm_conversation: false,
        live_skill_count: 0,
        conversation: false,
        runtime_generation: false,
        active_turn: false,
        operation: false,
        queued_messages: 0,
        ready: false,
        startup_markers: [false; 3],
        retained_markers: [false; 10],
        work_arrays: [Some(0), Some(0)],
    };
    let accepted = |evidence: &ManualStartupEvidence<'_>| {
        manual_startup_delete_allowed(evidence, Some(&lease), Some(&lease))
    };
    assert!(accepted(&eligible));
    for position in 0..eligible.startup_markers.len() {
        let mut changed = eligible;
        changed.startup_markers[position] = true;
        assert!(!accepted(&changed));
    }
    for position in 0..eligible.retained_markers.len() {
        let mut changed = eligible;
        changed.retained_markers[position] = true;
        assert!(!accepted(&changed));
    }
    for position in 0..eligible.work_arrays.len() {
        let mut changed = eligible;
        changed.work_arrays[position] = Some(1);
        assert!(!accepted(&changed));
        changed.work_arrays[position] = None;
        assert!(!accepted(&changed));
    }

    let mut claimed = lease.clone();
    claimed.op_fence += 1;
    assert!(!manual_startup_delete_allowed(&eligible, Some(&claimed), Some(&lease)));
    assert!(!manual_startup_delete_allowed(&eligible, Some(&lease), None));
}

#[test]
fn empty_effect_journal_needs_every_absence_and_empty_array() {
    let empty = [Some(0), Some(0)];
    assert!(rules::effect_journal_is_empty(&[], &[]));
    assert!(rules::effect_journal_is_empty(&[false], &[Some(0)]));
    assert!(rules::effect_journal_is_empty(
        &[false, false, false],
        &empty
    ));
    assert!(!rules::effect_journal_is_empty(&[true, false], &empty));
    assert!(!rules::effect_journal_is_empty(
        &[false, false, true],
        &empty
    ));
    assert!(!rules::effect_journal_is_empty(&[], &[Some(0), Some(1)]));
    assert!(!rules::effect_journal_is_empty(&[], &[None, Some(0)]));
    assert!(!rules::effect_journal_is_empty(&[], &[Some(0), None]));
}
use mongodb::bson::{doc, Bson, Document};
use serde_json::json;
use std::{cell::RefCell, task::Poll};

const NOW: &str = "2026-09-05T00:30:01Z";

pub(super) fn sandbox() -> Sandbox {
    Sandbox {
        id: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId("owner".into()),
        name: "lifecycle".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_lifecycle".into()),
            revision: 3,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::default(),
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
        created_at: "2026-09-05T00:00:00Z".into(),
        updated_at: NOW.into(),
        retired_at: Some(NOW.into()),
        purge_after: None,
        revision: 7,
    }
}

pub(super) fn agent() -> Agent {
    Agent {
        id: AgentId("agt_fixture".into()),
        worktree_id: WorktreeId("wkt_fixture".into()),
        workspace_id: WorkspaceId("wks_fixture".into()),
        sandbox_id: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId("owner".into()),
        creation_key: "create-fixture".into(),
        creation_fingerprint: "c".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_lifecycle".into()),
            revision: 2,
            digest: "d".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: String::new(),
            },
        },
        capabilities: Default::default(),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: None,
            runtime_generation: Some(4),
            last_seq: 0,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: "2026-09-05T00:00:00Z".into(),
        updated_at: NOW.into(),
        ready_at: Some("2026-09-05T00:00:01Z".into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 5,
    }
}

fn fixture() -> (Document, Sandbox) {
    let sandbox = sandbox();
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
fn cleanup_admits_retained_work_and_refuses_new_input() {
    let mut current = agent();
    let queued = QueuedAgentMessage::new(1, "existing".into(), NOW.into()).unwrap();
    current.conversation.queued_messages.push(queued);
    let mut mutation = AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: current.revision,
        expected_last_seq: 0,
        runtime_generation: 4,
        agent: current.clone(),
        appended_at: NOW.into(),
        agent_logs: vec![],
    };
    let closed = doc! { "channel_reuse_cleanup_admission": Bson::Null };
    assert!(cleanup_admission::require(&closed, &current, &mutation).is_ok());

    let new = QueuedAgentMessage::new(2, "new".into(), NOW.into()).unwrap();
    mutation.agent.conversation.queued_messages.push(new);
    assert!(matches!(
        cleanup_admission::require(&closed, &current, &mutation),
        Err(SandboxStoreError::Conflict)
    ));
    mutation.agent.conversation.queued_messages.pop();
    mutation.agent.conversation.first_message =
        Some(FirstMessageRecord::new("fixture-origin", "first", NOW).unwrap());
    assert!(matches!(
        cleanup_admission::require(&closed, &current, &mutation),
        Err(SandboxStoreError::Conflict)
    ));
    mutation.agent.conversation.first_message = None;

    let pending = AgentOperationRecord::new(
        3,
        4,
        7,
        AgentOperationIntent::send_message("new operation"),
        NOW.into(),
    )
    .unwrap();
    mutation.agent.conversation.operation = Some(pending.clone());
    assert!(matches!(
        cleanup_admission::require(&closed, &current, &mutation),
        Err(SandboxStoreError::Conflict)
    ));
    current.conversation.operation = Some(pending);
    assert!(cleanup_admission::require(&closed, &current, &mutation).is_ok());

    current.conversation.active_turn = Some(7);
    mutation.agent.conversation.active_turn = Some(9);
    mutation.agent_logs.push(AgentLogKind::OwnerMessage {
        content: "continuation".into(),
    });
    mutation.agent.conversation.operation = Some(
        AgentOperationRecord::new(
            4,
            4,
            9,
            AgentOperationIntent::steer("continuation"),
            NOW.into(),
        )
        .unwrap(),
    );
    assert!(matches!(
        cleanup_admission::require(&closed, &current, &mutation),
        Err(SandboxStoreError::Conflict)
    ));
    mutation
        .agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .turn_sequence = 7;
    assert!(cleanup_admission::require(&closed, &current, &mutation).is_ok());

    mutation.agent.conversation.operation = None;
    current.conversation.operation = None;
    mutation.agent_logs.clear();
    mutation.agent_logs.push(AgentLogKind::AgentMessage {
        content: "retained reply".into(),
    });
    assert!(cleanup_admission::require(&closed, &current, &mutation).is_ok());
    mutation.agent_logs.push(AgentLogKind::TurnStarted {
        turn_sequence: 2,
        model: None,
        origin_key: None,
    });
    assert!(matches!(
        cleanup_admission::require(&closed, &current, &mutation),
        Err(SandboxStoreError::Conflict)
    ));
    mutation.agent_logs.reverse();
    assert!(matches!(
        cleanup_admission::require(&closed, &current, &mutation),
        Err(SandboxStoreError::Conflict)
    ));
    mutation.command_claim = Some(CommandClaim {
        agent_id: current.id.clone(),
        command_id: AgentCommandId("fixture-command".into()),
        holder: "fixture-worker".into(),
        fence: 1,
    });
    assert!(cleanup_admission::require(&closed, &current, &mutation).is_ok());

    let mut executing = closed;
    executing.insert("channel_reuse_cleanup_execution", Bson::Null);
    assert!(matches!(
        cleanup_admission::require(&executing, &current, &mutation),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn binding_bson_versions_refuse_unsigned_values_above_the_signed_range() {
    assert_eq!(binding_version::integer(0).unwrap(), 0);
    assert_eq!(
        binding_version::integer(9_223_372_036_854_775_807).unwrap(),
        i64::MAX
    );
    assert!(matches!(
        binding_version::integer(9_223_372_036_854_775_808),
        Err(SandboxStoreError::Corrupt(reason))
            if reason == "binding version exceeds the BSON integer range"
    ));
}

#[test]
fn segment_envelope_and_seal_identity_bind_the_original_agent() {
    let agent = agent();
    let incarnation = digest::incarnation(&agent);
    let envelope = doc! {
        "document_schema_version": 2_i32,
        "agent_log_format": "segmented_v1",
        "agent_log_incarnation": &incarnation,
        "agent_log_head_revision": 1_i64,
    };
    assert!(validate_identity(&envelope, &agent).is_ok());
    let mut other = agent;
    other.creation_key = "other-creation".into();
    assert!(matches!(
        validate_identity(&envelope, &other),
        Err(SandboxStoreError::Corrupt(reason))
            if reason == "Agent log segment identity, format or integrity is invalid"
    ));
    assert_eq!(
        Seal::identity("agent", "generation", 7),
        "agent:generation:00000000000000000007"
    );
    assert_eq!(
        Seal::identity("agent", "generation", -7),
        "agent:generation:-0000000000000000007"
    );
}

#[test]
fn sealed_agent_leaf_compares_the_addressed_thirty_two_bytes() {
    let leaves = digest::binary([vec![0x21; 32], vec![0x42; 32]].concat());
    let first = digest::binary(vec![0x21; 32]);
    let second = digest::binary(vec![0x42; 32]);
    assert!(digest::check_leaf(&leaves, 0, &first).is_ok());
    assert!(digest::check_leaf(&leaves, 1, &second).is_ok());
    for (offset, leaf) in [(-1, &first), (1, &first), (2, &second)] {
        assert!(matches!(
            digest::check_leaf(&leaves, offset, leaf),
            Err(SandboxStoreError::Corrupt(reason))
                if reason == "Agent log segment identity, format or integrity is invalid"
        ));
    }
}

#[test]
fn retained_seal_binds_quantity_identity_and_predecessor() {
    let incarnation = "a".repeat(64);
    let mut seal = Seal {
        id: format!("agt_fixture:{incarnation}:00000000000000000000"),
        format_version: 1,
        agent_id: "agt_fixture".into(),
        incarnation,
        ordinal: 0,
        start_seq: 1,
        end_seq: 1,
        entry_count: 1,
        encoded_bytes: 12,
        previous_seal: None,
        prefix_count: 1,
        prefix_bytes: 12,
        leaf_digests: digest::binary(vec![0x12; 32]),
        seal_digest: digest::binary(Vec::new()),
        digest_version: "sha256_raw_bson_v1".into(),
        sealing_operation: "seal-first".into(),
        source_format: "legacy_v1".into(),
        storage_kind: "mongo".into(),
    };
    seal.seal_digest = seal.digest();
    let document = mongodb::bson::serialize_to_document(&seal).unwrap();
    assert_eq!(Seal::read(document).unwrap(), seal);
    let mut invalid = seal.clone();
    invalid.leaf_digests.bytes.extend([0u8; 32]);
    invalid.seal_digest = invalid.digest();
    assert!(invalid.validate().is_err());
    let mut next = seal.clone();
    next.ordinal = 1;
    next.start_seq = 2;
    next.end_seq = 2;
    next.prefix_count = 2;
    next.prefix_bytes = 24;
    next.previous_seal = Some(seal.seal_digest.clone());
    next.id = format!("agt_fixture:{}:00000000000000000001", next.incarnation);
    next.seal_digest = next.digest();
    assert!(next.validate().is_ok());
    assert!(next.follows(&seal).is_ok());
    next.start_seq = 3;
    assert!(next.follows(&seal).is_err());
}

#[test]
fn retained_marker_epoch_and_lowercase_bytes_have_exact_boundaries() {
    assert!(rules::retains_channel_storage(&[false, true, false]));
    assert!(!rules::retains_channel_storage(&[false, false, false]));
    assert!(rules::failed_epoch_is_current(Some(8), 8));
    assert!(!rules::failed_epoch_is_current(Some(8), 7));
    assert!(rules::lower_hex_64(&[b'a'; 64]));
    assert!(!rules::lower_hex_64(&[b'A'; 64]));
}

#[tokio::test]
async fn transaction_page_validates_before_reading_and_stops_at_first_refusal() {
    let seen = RefCell::new(Vec::new());
    let unopened = stream::poll_fn(|_| {
        seen.borrow_mut().push("unexpected read");
        Poll::Ready(None)
    });
    let error = transaction_page::collect(unopened, 0).await.unwrap_err();
    assert_eq!(
        error.get_custom::<&str>().copied(),
        Some("transaction page limit must be 1..=256")
    );
    assert!(seen.borrow().is_empty());

    let mut rows = [
        ("first", Ok(doc! {"_id": "first"})),
        ("over limit", Ok(doc! {"_id": "second"})),
        ("must stay unread", Ok(doc! {"_id": "third"})),
    ]
    .into_iter();
    let reader = stream::poll_fn(|_| {
        Poll::Ready(rows.next().map(|(label, item)| {
            seen.borrow_mut().push(label);
            item
        }))
    });
    let error = transaction_page::collect(reader, 1).await.unwrap_err();
    assert_eq!(
        error.get_custom::<&str>().copied(),
        Some("transaction page exceeds its row budget")
    );
    assert_eq!(*seen.borrow(), ["first", "over limit"]);
}
