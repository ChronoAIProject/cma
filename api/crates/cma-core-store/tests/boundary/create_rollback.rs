use cma_core_store::create_rollback::DetachedHomeAuthority;
use mongodb::bson::doc;

#[test]
fn rollback_home_applies_the_original_pending_record_and_rejects_foreign_evidence() {
    use cma_core_store::create_rollback::{terminal_receipt::bind_rollback_home, RollbackHome};
    use cma_sandbox_domain::lease::MajorOpKind::ProvisionSandbox;
    use layer2_core::sandbox::{SandboxHome, SandboxStatus, SandboxStoreError};
    use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest};

    let mut parent = super::legacy_receipts::sandbox("sbx-home");
    parent.status = SandboxStatus::Failed;
    let request = HomeVolumeRequest {
        volume_id: "home-a".into(),
        sandbox_id: "sbx-home".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "storage-a".into(),
            capacity_gib: 16,
            template_name: "template-a".into(),
            template_generation: "generation-a".into(),
        },
        scope: None,
    };
    let receipt = HomeVolumeReceipt {
        volume_id: "home-a".into(),
        request_sha256: request.computed_sha256(),
        storage_reference: "storage-a".into(),
        storage_generation: "storage-uid-a".into(),
        native_authority: None,
    };
    parent.lifecycle.home = Some(Box::new(SandboxHome {
        request: request.clone(),
        receipt: None,
        released: false,
        native_pool: None,
    }));

    let mut waiting = parent.clone();
    bind_rollback_home(
        &mut waiting,
        ProvisionSandbox,
        Some(RollbackHome::Outstanding),
        None,
        None,
    )
    .unwrap();
    assert_eq!(waiting.lifecycle.home, parent.lifecycle.home);

    let mut released = parent.clone();
    bind_rollback_home(&mut released, ProvisionSandbox, None, None, None).unwrap();
    let released_home = released.lifecycle.home.as_ref().unwrap();
    assert_eq!(released_home.request, request);
    assert!(released_home.released && released_home.receipt.is_none());

    let mut bound = parent.clone();
    bind_rollback_home(
        &mut bound,
        ProvisionSandbox,
        Some(RollbackHome::Observed(Box::new(receipt.clone()))),
        None,
        None,
    )
    .unwrap();
    let bound_home = bound.lifecycle.home.as_ref().unwrap();
    assert_eq!(bound_home.request, request);
    assert_eq!(bound_home.receipt.as_ref(), Some(&receipt));
    assert!(!bound_home.released);

    assert!(matches!(
        bind_rollback_home(
            &mut bound,
            ProvisionSandbox,
            Some(RollbackHome::Outstanding),
            None,
            None
        ),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        bound.lifecycle.home.as_ref().unwrap().receipt.as_ref(),
        Some(&receipt)
    );

    let mut foreign = receipt;
    foreign.volume_id = "home-foreign".into();
    let mut corrupt = parent.clone();
    assert!(matches!(
        bind_rollback_home(
            &mut corrupt,
            ProvisionSandbox,
            Some(RollbackHome::Observed(Box::new(foreign))),
            None,
            None
        ),
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(corrupt.lifecycle.home, parent.lifecycle.home);
}

#[test]
fn detached_stored_home_only_reuses_unreleased_non_pool_records() {
    use cma_core_store::create_rollback::rules::{
        detached_stored_home, DetachedStoredHome, RollbackHomeCandidate,
    };

    let candidate = |released, has_receipt, has_native_pool| {
        Some(RollbackHomeCandidate {
            home: "home-a",
            released,
            has_receipt,
            has_native_pool,
        })
    };
    assert!(matches!(
        detached_stored_home(None::<RollbackHomeCandidate<&str>>),
        DetachedStoredHome::Install
    ));
    assert!(matches!(
        detached_stored_home(candidate(false, false, false)),
        DetachedStoredHome::CheckRequest("home-a")
    ));
    assert!(matches!(
        detached_stored_home(candidate(false, true, false)),
        DetachedStoredHome::CheckReceipt("home-a")
    ));
    assert!(matches!(
        detached_stored_home(candidate(true, true, false)),
        DetachedStoredHome::Conflict
    ));
    assert!(matches!(
        detached_stored_home(candidate(false, false, true)),
        DetachedStoredHome::Conflict
    ));
}

#[test]
fn detached_cleanup_requires_same_member_name_and_uid() {
    use cma_core_store::create_rollback::rules::detached_cleanup_member_matches;

    let expected = ("sbx-a", "uid-a");
    assert!(detached_cleanup_member_matches(expected, expected));
    assert!(!detached_cleanup_member_matches(
        ("sbx-a", "uid-b"),
        expected
    ));
    assert!(!detached_cleanup_member_matches(
        ("sbx-b", "uid-a"),
        expected
    ));
}

#[test]
fn detached_home_requires_exclusive_provisioning_and_native_authority() {
    use cma_core_store::create_rollback::rules::detached_home_route;
    use cma_sandbox_domain::lease::MajorOpKind::{ProvisionSandbox, ReviveSandbox};

    let detached = Some(("home-a", Some("claim-a")));
    assert_eq!(
        detached_home_route(ProvisionSandbox, false, detached),
        Ok(Some(("home-a", "claim-a"))),
    );
    assert_eq!(
        detached_home_route(ProvisionSandbox, true, detached),
        Err(())
    );
    assert_eq!(detached_home_route(ReviveSandbox, false, detached), Err(()));
    assert_eq!(
        detached_home_route(ProvisionSandbox, false, Some(("home-a", None::<&str>))),
        Err(()),
    );
    assert_eq!(
        detached_home_route::<&str, &str>(ReviveSandbox, true, None),
        Ok(None)
    );
}

#[test]
fn ordinary_home_routes_only_pending_unattached_records() {
    use cma_core_store::create_rollback::rules::{
        ordinary_home_route, OrdinaryHomeRoute, RollbackHomeCandidate,
    };

    let home = |released, has_receipt, has_native_pool| {
        Some(RollbackHomeCandidate {
            home: "home-a",
            released,
            has_receipt,
            has_native_pool,
        })
    };
    assert!(matches!(
        ordinary_home_route(home(false, false, false), Some(Some("receipt-a"))),
        OrdinaryHomeRoute::Bind("home-a", "receipt-a"),
    ));
    assert!(matches!(
        ordinary_home_route(home(false, false, false), Some(None::<&str>)),
        OrdinaryHomeRoute::Keep,
    ));
    assert!(matches!(
        ordinary_home_route(home(false, false, false), None::<Option<&str>>),
        OrdinaryHomeRoute::Release("home-a"),
    ));
    for unavailable in [
        None,
        home(true, false, false),
        home(false, true, false),
        home(false, false, true),
    ] {
        assert!(matches!(
            ordinary_home_route(unavailable, Some(Some("receipt-a"))),
            OrdinaryHomeRoute::Conflict,
        ));
    }
}

#[test]
fn startup_operation_identity_preserves_recorded_keys_and_ingress_scope() {
    use cma_core_store::create_rollback::{
        rules::{startup_identity, StartupIdentity},
        startup_operation_id,
    };
    use layer2_core::{sandbox::AgentOrigin, SubjectId};

    let owner = SubjectId::new("subject-a");
    assert_eq!(
        startup_operation_id(
            &AgentOrigin::Lifecycle {
                operation_id: "op-original".into(),
            },
            &owner,
            "creation-b",
        ),
        "op-original",
    );
    assert_eq!(
        startup_operation_id(
            &AgentOrigin::Lifecycle {
                operation_id: String::new(),
            },
            &owner,
            "creation-b",
        ),
        "",
    );
    assert_eq!(
        startup_operation_id(&AgentOrigin::Manual, &owner, "creation-b"),
        "af1ec3173a0232a696635d438240f1f357575d78228bff4db87fe15e4c578d52",
    );
    let StartupIdentity::Ingress { owner, route, key } =
        startup_identity(None, "subject-a", "creation-b")
    else {
        panic!("missing lifecycle ID must select ingress scope");
    };
    assert_eq!(
        (owner, route, key),
        ("subject-a", "start_agent", "creation-b")
    );
}

#[test]
fn prepared_agent_lease_requires_the_original_executing_reservation() {
    use cma_core_store::create_rollback::rules::prepared_agent_lease_matches;
    use cma_sandbox_domain::{
        lease::{LeaseObservation, MajorOpKind},
        OpExecPhase,
    };

    let original = LeaseObservation {
        id: "op-original",
        kind: MajorOpKind::StartAgent,
        fence: 1,
        owner: "member-a",
        until_ms: 40,
        deadline_ms: 50,
        phase: OpExecPhase::Executing,
        origin: 1,
    };
    assert!(prepared_agent_lease_matches("op-original", &original));
    assert!(!prepared_agent_lease_matches("op-other", &original));
    for changed in [
        LeaseObservation {
            fence: 2,
            ..original
        },
        LeaseObservation {
            origin: 2,
            ..original
        },
        LeaseObservation {
            kind: MajorOpKind::StopAgent,
            ..original
        },
        LeaseObservation {
            phase: OpExecPhase::FencingRollback,
            ..original
        },
    ] {
        assert!(!prepared_agent_lease_matches("op-original", &changed));
    }
}

#[test]
fn startup_lineage_requires_the_original_starting_child() {
    use cma_core_store::create_rollback::rules::startup_lineage_matches;
    use cma_sandbox_domain::status::AgentStatus;

    let original = ("sandbox-a", "subject-a", Some("op-original"));
    assert!(startup_lineage_matches(
        original,
        original,
        AgentStatus::Starting,
    ));
    for foreign in [
        ("sandbox-b", "subject-a", Some("op-original")),
        ("sandbox-a", "subject-b", Some("op-original")),
        ("sandbox-a", "subject-a", Some("op-foreign")),
        ("sandbox-a", "subject-a", None),
    ] {
        assert!(!startup_lineage_matches(
            original,
            foreign,
            AgentStatus::Starting
        ));
    }
    let manual = ("sandbox-a", "subject-a", None);
    assert!(!startup_lineage_matches(
        manual,
        manual,
        AgentStatus::Starting
    ));
    assert!(!startup_lineage_matches(
        original,
        original,
        AgentStatus::Ready
    ));
}

#[test]
fn startup_receipt_requires_the_exact_child_when_present() {
    use cma_core_store::create_rollback::rules::startup_receipt_matches;

    assert!(startup_receipt_matches("agt-a", Some("agt-a"), true));
    assert!(startup_receipt_matches("agt-a", Some("agt-a"), false));
    assert!(!startup_receipt_matches("agt-a", Some("agt-b"), true));
    assert!(!startup_receipt_matches("agt-a", Some("agt-b"), false));
    assert!(startup_receipt_matches("agt-a", None, false));
    assert!(!startup_receipt_matches("agt-a", None, true));
}

#[test]
fn startup_parent_failure_requires_unclaimed_custody() {
    use cma_core_store::create_rollback::rules::{startup_failure_route, StartupFailureRoute};
    use cma_sandbox_domain::lease::MajorOpKind;

    let cold = Some(MajorOpKind::ProvisionSandbox);
    let StartupFailureRoute::RequireNoRuntimeEffects { class } =
        startup_failure_route(cold, "unclaimed")
    else {
        panic!("cold parent requires the no-runtime-effects check");
    };
    assert_eq!(class, "agent_parent_failed");
    assert!(matches!(
        startup_failure_route(cold, "member-a"),
        StartupFailureRoute::Conflict
    ));
    assert!(matches!(
        startup_failure_route(Some(MajorOpKind::ReviveSandbox), "member-a"),
        StartupFailureRoute::Original
    ));
    assert!(matches!(
        startup_failure_route(None, "unclaimed"),
        StartupFailureRoute::Original
    ));
}

fn cold_startup() -> (
    layer2_core::sandbox::Sandbox,
    cma_core_store::create_rollback::CreateStartup,
) {
    use cma_core_store::create_rollback::CreateStartup;
    use layer2_core::sandbox::{
        AgentOrigin, AgentStatus, FirstMessageRecord, SandboxOrigin, SandboxStatus,
    };
    use mongodb::bson::deserialize_from_document;

    let operation_id = "create:sbx_lifecycle";
    let mut parent = super::legacy_receipts::sandbox("sbx_lifecycle");
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: operation_id.into(),
    };
    parent.status = SandboxStatus::Provisioning;
    parent.retired_at = None;
    parent.hydrate_operation_lease(Some(
        deserialize_from_document(doc! {
            "op_id": operation_id, "op_kind": "provision_sandbox", "op_fence": 2_i64,
            "admitted_fence": 1_i64, "owner_member": "parent-member",
            "lease_until_ms": 100_i64, "deadline_at_ms": 200_i64, "phase": "fencing_rollback",
        })
        .unwrap(),
    ));

    let mut child = super::retained_decisions::agent();
    child.status = AgentStatus::Starting;
    child.origin = AgentOrigin::Lifecycle {
        operation_id: operation_id.into(),
    };
    child.ready_at = None;
    child.conversation.runtime_generation = None;
    child.conversation.first_message = Some(
        FirstMessageRecord::new("create:first", "Start work", "2026-09-05T00:30:01Z").unwrap(),
    );
    let startup = CreateStartup {
        agent: child,
        lease: deserialize_from_document(doc! {
            "op_id": operation_id, "op_kind": "start_agent", "op_fence": 1_i64,
            "admitted_fence": 1_i64, "owner_member": "unclaimed",
            "lease_until_ms": 100_i64, "deadline_at_ms": 200_i64, "phase": "executing",
        })
        .unwrap(),
        receipt: None,
        hold: None,
    };
    (parent, startup)
}

#[test]
fn cold_create_settles_only_the_unclaimed_effect_free_startup_child() {
    use layer2_core::sandbox::{
        AgentStatus, FirstMessageDelivery, SandboxStoreError, TypedFailure,
    };

    let at = "2026-09-05T00:31:00Z";
    let (parent, startup) = cold_startup();
    let cause = TypedFailure {
        class: "provider_failed".into(),
        detail: "provider could not finish startup".into(),
    };

    let failed = startup.failed_child(&parent, &cause, at).unwrap();
    assert_eq!(failed.id, startup.agent.id);
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(failed.revision, startup.agent.revision + 1);
    assert_eq!(
        failed.conversation.last_seq,
        startup.agent.conversation.last_seq + 1
    );
    assert_eq!(failed.updated_at, at);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_parent_failed"
    );
    assert_eq!(failed.failure.as_ref().unwrap().detail, cause.detail);
    let first = failed.conversation.first_message.as_ref().unwrap();
    assert_eq!(first.state, FirstMessageDelivery::Failed);
    assert_eq!(first.failed_at.as_deref(), Some(at));
    assert_eq!(first.turn_sequence, None);
    assert_eq!(first.failure.as_ref().unwrap().code, "agent_startup_failed");
    assert_eq!(startup.agent.status, AgentStatus::Starting);
    assert_eq!(
        startup
            .agent
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .state,
        FirstMessageDelivery::Queued
    );

    let mut malformed = startup.clone();
    malformed
        .agent
        .conversation
        .first_message
        .as_mut()
        .unwrap()
        .payload_sha256 = "f".repeat(64);
    assert!(matches!(
        malformed.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::Corrupt(_))
    ));

    let mut effectful = malformed.clone();
    effectful.agent.conversation.runtime_generation = Some(4);
    assert!(matches!(
        effectful.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(effectful.agent.conversation.runtime_generation, Some(4));

    let mut claimed = malformed;
    claimed.lease.owner_member = "claiming-member".into();
    assert!(matches!(
        claimed.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn one_cleanup_debt_or_an_attempted_message_keeps_the_startup_child() {
    use layer2_core::sandbox::{
        AgentCleanupDebt, FirstMessageDelivery, SandboxStoreError, TypedFailure,
    };

    let at = "2026-09-05T00:31:00Z";
    let (parent, startup) = cold_startup();
    let cause = TypedFailure {
        class: "provider_failed".into(),
        detail: "provider could not finish startup".into(),
    };

    let mut indebted = startup.clone();
    indebted
        .agent
        .work
        .cleanup_debt
        .push(AgentCleanupDebt::open("open-1".into(), "a".repeat(64)));
    assert!(matches!(
        indebted.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::Conflict)
    ));

    let mut unstated = cause.clone();
    unstated.detail = " ".into();
    assert!(matches!(
        startup.failed_child(&parent, &unstated, at),
        Err(SandboxStoreError::Corrupt(_))
    ));

    // An earlier refusal of the message stays, and the Agent still fails.
    let mut refused = startup.clone();
    let first = refused.agent.conversation.first_message.as_mut().unwrap();
    first
        .refuse_session_capacity("2026-09-05T00:30:30Z".into())
        .unwrap();
    let earlier = first.clone();
    let failed = refused.failed_child(&parent, &cause, at).unwrap();
    assert_eq!(failed.conversation.first_message, Some(earlier));

    let mut attempted = startup;
    let first = attempted.agent.conversation.first_message.as_mut().unwrap();
    first
        .fence_dispatch(1, 1, "2026-09-05T00:30:30Z".into())
        .unwrap();
    assert_eq!(first.state, FirstMessageDelivery::DispatchFenced);
    assert!(matches!(
        attempted.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn failed_child_preserves_first_message_agent_failure_and_sequence_precedence() {
    use layer2_core::sandbox::{SandboxModelError, SandboxStoreError, TypedFailure};

    let at = "2026-09-05T00:31:00Z";
    let (parent, mut startup) = cold_startup();
    let cause = TypedFailure {
        class: "provider_failed".into(),
        detail: "provider could not finish startup".into(),
    };
    startup.agent.conversation.last_seq = u64::MAX;
    assert!(matches!(
        startup.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::SequenceConflict)
    ));

    startup.agent.revision = u64::MAX;
    let mut failed = startup.agent.clone();
    let revision_error = failed
        .fail(
            TypedFailure {
                class: "agent_parent_failed".into(),
                detail: cause.detail.clone(),
            },
            at.into(),
        )
        .unwrap_err();
    assert_eq!(
        revision_error,
        SandboxModelError::invalid_value("agent.revision")
    );
    assert!(matches!(
        startup.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::Corrupt(reason)) if reason == revision_error.to_string()
    ));

    let first = startup.agent.conversation.first_message.as_mut().unwrap();
    first.payload_sha256 = "f".repeat(64);
    let first_error = first.clone().fail_startup(at.into()).unwrap_err();
    assert_eq!(
        first_error,
        SandboxModelError::invalid_value("agent.conversation.first_message")
    );
    let original = startup.agent.clone();
    assert!(matches!(
        startup.failed_child(&parent, &cause, at),
        Err(SandboxStoreError::Corrupt(reason)) if reason == first_error.to_string()
    ));
    assert_eq!(startup.agent, original);
}

#[test]
fn startup_write_keeps_original_operation_and_separate_revisions() {
    use cma_core_store::create_rollback::rules::startup_write_authority;

    let authority = startup_write_authority("op-a", 4, 9, 8).unwrap();
    assert_eq!(authority.operation_id, "op-a");
    assert_eq!(authority.fence, 4);
    assert_eq!(authority.settled_revision, 9);
    assert_eq!(authority.current_revision, 8);

    let last = 9_223_372_036_854_775_807;
    let first_outside = last + 1;
    let maximum = startup_write_authority("op-a", last, last, last).unwrap();
    assert_eq!(maximum.current_revision, i64::MAX);
    assert!(startup_write_authority("op-a", first_outside, 9, 8).is_none());
    assert!(startup_write_authority("op-a", 4, first_outside, 8).is_none());
    assert!(startup_write_authority("op-a", 4, 9, first_outside).is_none());
}

#[test]
fn startup_publication_writes_agent_before_parent_and_command() {
    use cma_core_store::create_rollback::rules::{startup_publication, StartupPublication};

    let write = ("agt-a", 8, 9);
    let event = ("sbx-a", "agt-a");
    let command = ("cmd-a", Some("hold-a"));
    assert!(matches!(
        startup_publication(write, event, Some(command)),
        [
            Some(StartupPublication::WriteAgent(("agt-a", 8, 9))),
            Some(StartupPublication::AppendParentEvent(("sbx-a", "agt-a"))),
            Some(StartupPublication::SettleCommand(("cmd-a", Some("hold-a")))),
        ]
    ));
    assert!(matches!(
        startup_publication(write, event, Some(("cmd-a", None::<&str>))),
        [
            Some(StartupPublication::WriteAgent(_)),
            Some(StartupPublication::AppendParentEvent(_)),
            Some(StartupPublication::SettleCommand(("cmd-a", None))),
        ]
    ));
    assert!(matches!(
        startup_publication(write, event, None::<(&str, Option<&str>)>),
        [
            Some(StartupPublication::WriteAgent(_)),
            Some(StartupPublication::AppendParentEvent(_)),
            None,
        ]
    ));
}

#[test]
fn detached_home_authority_serializes_identical_home_receipt_compactly_and_round_trips() {
    use layer3_adapter::{
        HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
        HomeVolumeRequest,
    };

    let request = HomeVolumeRequest {
        volume_id: "vol-compact-1".into(),
        sandbox_id: "sbx-compact-1".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "standard-rwo".into(),
            capacity_gib: 10,
            template_name: "tpl-default".into(),
            template_generation: "gen-1".into(),
        },
        scope: None,
    };
    let receipt = HomeVolumeReceipt {
        native_authority: None,
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "home-cma-pool-1".into(),
        storage_generation: "pvc-uid-1".into(),
    };
    let authority = DetachedHomeAuthority {
        claim_name: "cma-claim-1".into(),
        claim_uid: "claim-uid-1".into(),
        sandbox_name: "cma-pool-1-abc".into(),
        sandbox_uid: "sbx-uid-1".into(),
        pvc_name: "home-cma-pool-1-abc".into(),
        pvc_uid: "pvc-uid-1".into(),
        pool_id: "pool-1".into(),
        image: "localhost:5000/cma-runtime@sha256:1111".into(),
        home_attachment: HomeVolumeAttachment {
            request,
            receipt: receipt.clone(),
        },
        home_receipt: receipt,
    };
    let encoded = mongodb::bson::serialize_to_document(&authority).unwrap();
    let receipt_doc = encoded.get_document("home_receipt").unwrap();
    assert_eq!(receipt_doc.get_str("volume_id").unwrap(), "vol-compact-1");
    assert_eq!(
        receipt_doc.get_str("storage_reference").unwrap(),
        "home-cma-pool-1"
    );
    let decoded: DetachedHomeAuthority = mongodb::bson::deserialize_from_document(encoded).unwrap();
    assert_eq!(decoded, authority);

    let mut legacy_compact = mongodb::bson::serialize_to_document(&authority).unwrap();
    legacy_compact.insert("home_receipt", doc! { "volume_id": "vol-compact-1" });
    let decoded_compact: DetachedHomeAuthority =
        mongodb::bson::deserialize_from_document(legacy_compact.clone()).unwrap();
    assert_eq!(decoded_compact, authority);

    legacy_compact.insert("home_receipt", doc! { "volume_id": "vol-other" });
    let error = mongodb::bson::deserialize_from_document::<DetachedHomeAuthority>(legacy_compact)
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("compact home_receipt volume_id disagrees with home_attachment.receipt"));
}

#[test]
fn v2_claim_guard_preserves_the_stored_record() {
    use cma_core_store::create_rollback::{V2ClaimGuardRecord, V2_CLAIM_GUARD};

    let guard = V2ClaimGuardRecord {
        debt_key: "debt-1".into(),
        claim_key: "claim-key-2".into(),
        claim_name: "claim-3".into(),
        pool_id: "pool-4".into(),
        op_id: "operation-5".into(),
        origin_fence: 6,
        runtime_generation: 7,
    };
    let stored = doc! {
        "debt_key": "debt-1",
        "claim_key": "claim-key-2",
        "claim_name": "claim-3",
        "pool_id": "pool-4",
        "op_id": "operation-5",
        "origin_fence": 6_i64,
        "runtime_generation": 7_i64,
    };
    let encoded = mongodb::bson::serialize_to_document(&guard).unwrap();
    assert_eq!(V2_CLAIM_GUARD, "warm_pool_v2_claim_guard");
    assert_eq!(encoded, stored);
    assert!(encoded.keys().eq(stored.keys()));
    let decoded: V2ClaimGuardRecord = mongodb::bson::deserialize_from_document(stored).unwrap();
    assert_eq!(decoded, guard);

    let mut unknown = encoded;
    unknown.insert("unknown", true);
    assert!(mongodb::bson::deserialize_from_document::<V2ClaimGuardRecord>(unknown).is_err());
}

#[test]
fn startup_child_needs_lineage_lease_and_receipt_together() {
    use cma_core_store::create_rollback::rules::startup_child_admitted;
    use cma_sandbox_domain::status::AgentStatus;

    let original = ("sbx-a", "subject-a", Some("op-a"));
    let foreign = ("sbx-b", "subject-a", Some("op-a"));
    let receipt = ("agt-a", Some("agt-a"), true);
    let starting = AgentStatus::Starting;
    assert!(startup_child_admitted(
        original, original, starting, true, receipt
    ));
    assert!(!startup_child_admitted(
        foreign, original, starting, true, receipt
    ));
    assert!(!startup_child_admitted(
        original, original, starting, false, receipt
    ));
    assert!(!startup_child_admitted(
        original,
        original,
        starting,
        true,
        ("agt-a", None, true)
    ));
    assert!(!startup_child_admitted(
        original,
        original,
        AgentStatus::Ready,
        true,
        receipt
    ));
}

#[test]
fn startup_failure_class_refuses_a_child_with_runtime_effects() {
    use cma_core_store::create_rollback::rules::{startup_failure_class, StartupFailureRoute};

    let cold = || StartupFailureRoute::RequireNoRuntimeEffects {
        class: "agent_parent_failed",
    };
    assert_eq!(
        startup_failure_class(cold(), true),
        Ok(Some("agent_parent_failed"))
    );
    assert_eq!(startup_failure_class(cold(), false), Err(()));
    for effect_free in [false, true] {
        assert_eq!(
            startup_failure_class(StartupFailureRoute::Original, effect_free),
            Ok(None)
        );
        assert_eq!(
            startup_failure_class(StartupFailureRoute::Conflict, effect_free),
            Err(())
        );
    }
}

#[test]
fn detached_home_step_binds_or_keeps_only_the_same_record() {
    use cma_core_store::create_rollback::rules::{
        detached_home_step, DetachedHomeStep, DetachedStoredHome,
    };

    let step = |stored: DetachedStoredHome<(&'static str, &'static str)>| {
        detached_home_step(
            stored,
            "request-a",
            "receipt-a",
            |home, request| home.0 == request,
            |home, receipt| home.1 == receipt,
        )
    };
    assert!(matches!(
        step(DetachedStoredHome::CheckRequest(("request-a", "other"))),
        DetachedHomeStep::Bind(("request-a", "other"))
    ));
    assert!(matches!(
        step(DetachedStoredHome::CheckRequest(("other", "receipt-a"))),
        DetachedHomeStep::Conflict
    ));
    assert!(matches!(
        step(DetachedStoredHome::CheckReceipt(("other", "receipt-a"))),
        DetachedHomeStep::Keep
    ));
    assert!(matches!(
        step(DetachedStoredHome::CheckReceipt(("request-a", "other"))),
        DetachedHomeStep::Conflict
    ));
    assert!(matches!(
        step(DetachedStoredHome::Install),
        DetachedHomeStep::Install
    ));
    assert!(matches!(
        step(DetachedStoredHome::Conflict),
        DetachedHomeStep::Conflict
    ));
}

#[test]
fn detached_cleanup_needs_the_claim_and_its_member() {
    use cma_core_store::create_rollback::rules::detached_cleanup_admitted;

    let retained = ("sbx-a", "uid-a");
    let members = [("sbx-b", "uid-a"), ("sbx-a", "uid-b"), retained];
    let admitted = |cleanup: Option<(&str, &[(&str, &str)])>| {
        detached_cleanup_admitted(cleanup, "claim-a", retained, |claim, origin| {
            claim == origin
        })
    };
    assert!(admitted(Some(("claim-a", &members))));
    assert!(!admitted(Some(("claim-b", &members))));
    assert!(!admitted(Some(("claim-a", &members[..2]))));
    assert!(!admitted(Some(("claim-a", &[]))));
    assert!(!admitted(None));
}

#[test]
fn home_cleanup_is_recorded_only_for_the_same_request() {
    use cma_core_store::create_rollback::rules::home_cleanup_target;

    let target = |cleanup: Option<u8>, native: Option<u8>| {
        home_cleanup_target(cleanup, native, |cleanup, native| cleanup == native)
    };
    assert_eq!(target(Some(7), Some(7)), Ok(Some((7, 7))));
    assert_eq!(target(Some(7), Some(8)), Err(()));
    assert_eq!(target(Some(7), None), Err(()));
    assert_eq!(target(None, Some(7)), Ok(None));
    assert_eq!(target(None, None), Ok(None));
}

#[test]
fn a_pending_home_refuses_a_receipt_of_another_volume() {
    use cma_core_store::create_rollback::{terminal_receipt::bind_rollback_home, RollbackHome};
    use cma_sandbox_domain::lease::MajorOpKind::ProvisionSandbox;
    use layer2_core::sandbox::{SandboxHome, SandboxStoreError};
    use layer3_adapter::{
        agent_sandbox::{NativePoolClaim, NativePoolHomeOrigin},
        HomeVolumeReceipt,
    };

    let allocated = super::create_terminal_custody::cleanup_fixture().request;
    let request = allocated.home.clone();
    let receipt = HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            NativePoolClaim {
                request: allocated,
                name: "claim-a".into(),
                uid: "claim-uid".into(),
                resource_version: "3".into(),
                sandbox_name: Some("cma-pool-1-abc".into()),
            },
            "sbx-uid".into(),
            "pvc-uid".into(),
        ))),
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "home-cma-pool-1-abc".into(),
        storage_generation: "pvc-uid".into(),
    };
    let mut parent = super::legacy_receipts::sandbox("sbx-fixture");
    parent.lifecycle.home = Some(Box::new(SandboxHome {
        request,
        receipt: None,
        released: false,
        native_pool: None,
    }));
    let pending = parent.lifecycle.home.clone();
    let mut bind = |receipt: &HomeVolumeReceipt| {
        let observed = RollbackHome::Observed(Box::new(receipt.clone()));
        let result = bind_rollback_home(&mut parent, ProvisionSandbox, Some(observed), None, None);
        (result, parent.lifecycle.home.clone())
    };

    type Change = fn(&mut HomeVolumeReceipt);
    let changes: [Change; 6] = [
        |receipt| receipt.storage_generation = "another-pvc".into(),
        |receipt| receipt.storage_reference = "home-another".into(),
        |receipt| receipt.volume_id = "another-volume".into(),
        |receipt| receipt.request_sha256 = "f".repeat(64),
        |receipt| receipt.native_authority = None,
        |receipt| {
            let origin = receipt.native_authority.as_mut().unwrap();
            origin.claim.request.home.volume_id = "another-volume".into();
        },
    ];
    for change in changes {
        let mut other = receipt.clone();
        change(&mut other);
        let (result, stored) = bind(&other);
        assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
        assert_eq!(stored, pending);
    }
    let (result, stored) = bind(&receipt);
    result.unwrap();
    assert_eq!(stored.unwrap().receipt, Some(receipt));
}

#[test]
fn rollback_home_keeps_only_matching_detached_authority() {
    use cma_core_store::create_rollback::{terminal_receipt::bind_rollback_home, RollbackHome};
    use cma_sandbox_domain::lease::MajorOpKind::{ProvisionSandbox, ReviveSandbox};
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool, SandboxStoreError};
    use layer3_adapter::{
        agent_sandbox::{NativePoolClaim, NativePoolHomeOrigin, NativePoolMember},
        HomeVolumeAttachment, HomeVolumeReceipt,
    };

    let mut cleanup = super::create_terminal_custody::cleanup_fixture();
    let request = cleanup.request.home.clone();
    let claim = NativePoolClaim {
        request: cleanup.request.clone(),
        name: "claim-a".into(),
        uid: "claim-uid".into(),
        resource_version: "3".into(),
        sandbox_name: Some("cma-pool-1-abc".into()),
    };
    cleanup.claim = Some(claim.clone());
    cleanup.members = vec![
        NativePoolMember::new("cma-pool-1-other".into(), "sbx-uid".into(), None),
        NativePoolMember::new("cma-pool-1-abc".into(), "sbx-uid".into(), None),
    ];
    let receipt = HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            claim,
            "sbx-uid".into(),
            "pvc-uid".into(),
        ))),
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "home-cma-pool-1-abc".into(),
        storage_generation: "pvc-uid".into(),
    };
    let detached = DetachedHomeAuthority {
        claim_name: "claim-a".into(),
        claim_uid: "claim-uid".into(),
        sandbox_name: "cma-pool-1-abc".into(),
        sandbox_uid: "sbx-uid".into(),
        pvc_name: "home-cma-pool-1-abc".into(),
        pvc_uid: "pvc-uid".into(),
        pool_id: "pool-1".into(),
        image: "example.invalid/runtime".into(),
        home_attachment: HomeVolumeAttachment {
            request: request.clone(),
            receipt: receipt.clone(),
        },
        home_receipt: receipt.clone(),
    };
    let home = |receipt: Option<&HomeVolumeReceipt>| SandboxHome {
        request: request.clone(),
        receipt: receipt.cloned(),
        released: false,
        native_pool: None,
    };
    let mut parent = super::legacy_receipts::sandbox("sbx-fixture");
    parent.lifecycle.home = None;

    for stored in [None, Some(home(None)), Some(home(Some(&receipt)))] {
        let mut failed = parent.clone();
        failed.lifecycle.home = stored.map(Box::new);
        bind_rollback_home(
            &mut failed,
            ProvisionSandbox,
            None,
            Some(&detached),
            Some(&cleanup),
        )
        .unwrap();
        assert_eq!(
            failed.lifecycle.home.as_deref(),
            Some(&home(Some(&receipt)))
        );
    }

    let mut other_request = home(None);
    other_request.request.volume_id = "another-volume".into();
    let mut other_receipt = receipt.clone();
    other_receipt.storage_generation = "another-pvc".into();
    for stored in [other_request, home(Some(&other_receipt))] {
        let mut failed = parent.clone();
        failed.lifecycle.home = Some(Box::new(stored.clone()));
        assert!(matches!(
            bind_rollback_home(
                &mut failed,
                ProvisionSandbox,
                None,
                Some(&detached),
                Some(&cleanup)
            ),
            Err(SandboxStoreError::Conflict)
        ));
        assert_eq!(failed.lifecycle.home.as_deref(), Some(&stored));
    }

    let mut other_claim = cleanup.clone();
    other_claim.claim.as_mut().unwrap().uid = "another-claim".into();
    let mut other_members = cleanup.clone();
    other_members.members.truncate(1);
    for evidence in [None, Some(&other_claim), Some(&other_members)] {
        assert!(matches!(
            bind_rollback_home(
                &mut parent.clone(),
                ProvisionSandbox,
                None,
                Some(&detached),
                evidence
            ),
            Err(SandboxStoreError::Conflict)
        ));
    }
    for (kind, observed) in [
        (ReviveSandbox, None),
        (ProvisionSandbox, Some(RollbackHome::Outstanding)),
    ] {
        assert!(matches!(
            bind_rollback_home(
                &mut parent.clone(),
                kind,
                observed,
                Some(&detached),
                Some(&cleanup)
            ),
            Err(SandboxStoreError::Conflict)
        ));
    }

    let mut pooled = parent.clone();
    pooled.lifecycle.home = Some(Box::new(SandboxHome {
        native_pool: Some(Box::new(SandboxNativePool {
            request: cleanup.request.clone(),
            claim: cleanup.claim.clone(),
            cleanup: None,
            cleaned: false,
        })),
        ..home(None)
    }));
    let mut foreign = cleanup.clone();
    foreign.request.runtime_generation += 1;
    let before = pooled.lifecycle.home.clone();
    assert!(matches!(
        bind_rollback_home(&mut pooled, ProvisionSandbox, None, None, Some(&foreign)),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(pooled.lifecycle.home, before);
    bind_rollback_home(&mut pooled, ProvisionSandbox, None, None, Some(&cleanup)).unwrap();
    let recorded = pooled.lifecycle.home.as_ref().unwrap();
    assert_eq!(
        recorded.native_pool.as_ref().unwrap().cleanup.as_ref(),
        Some(&cleanup)
    );
    assert!(matches!(
        bind_rollback_home(
            &mut parent.clone(),
            ProvisionSandbox,
            None,
            None,
            Some(&cleanup)
        ),
        Err(SandboxStoreError::Conflict)
    ));
}

/// Record every write in order and refuse the write with the given number.
struct RecordedWrites {
    refused_at: usize,
    seen: std::sync::Mutex<Vec<String>>,
}

impl RecordedWrites {
    fn record(
        &self,
        write: String,
    ) -> Result<(), cma_core_store::sandbox_transactions::ApplyError> {
        let mut seen = self.seen.lock().unwrap();
        seen.push(write);
        if seen.len() == self.refused_at {
            Err(cma_core_store::sandbox_transactions::ApplyError::Domain(
                layer2_core::sandbox::SandboxStoreError::Conflict,
            ))
        } else {
            Ok(())
        }
    }
}

#[async_trait::async_trait]
impl cma_core_store::create_rollback::children::RollbackChildWrites for RecordedWrites {
    fn replacement_fields(
        &self,
        agent: &layer2_core::sandbox::Agent,
    ) -> Result<mongodb::bson::Document, layer2_core::sandbox::SandboxStoreError> {
        Ok(doc! {"status": agent.status.as_str()})
    }

    fn startup_filter(
        &self,
        agent_id: &str,
        fence: u64,
        revision: i64,
        lease: mongodb::bson::Document,
    ) -> Result<mongodb::bson::Document, cma_core_store::sandbox_transactions::ApplyError> {
        Ok(
            doc! {"_id": agent_id, "fence": fence as i64, "revision": revision, "op": lease.get_str("op_id").unwrap()},
        )
    }

    async fn write_failed_startup(
        &self,
        _session: &mut mongodb::ClientSession,
        current: &layer2_core::sandbox::Agent,
        next: &layer2_core::sandbox::Agent,
        log: &layer2_core::sandbox::AgentLogEntry,
        fields: mongodb::bson::Document,
        filter: mongodb::bson::Document,
    ) -> Result<(), cma_core_store::sandbox_transactions::ApplyError> {
        assert_eq!(log.seq, next.conversation.last_seq);
        assert_eq!(
            filter,
            doc! {
                "_id": current.id.as_str(), "fence": 1_i64,
                "revision": current.revision as i64, "op": "create:sbx_lifecycle",
            }
        );
        assert_eq!(
            fields,
            doc! {
                "status": "failed",
                "settled": {
                    "operation_id": "create:sbx_lifecycle", "op_fence": 1_i64,
                    "observation_generation": next.revision as i64,
                },
            }
        );
        self.record(format!("agent {}", next.id.as_str()))
    }

    async fn append_event(
        &self,
        _session: &mut mongodb::ClientSession,
        sandbox_id: &layer2_core::SandboxId,
        _at: String,
        _kind: layer2_core::sandbox::SandboxEventKind,
    ) -> Result<(), cma_core_store::sandbox_transactions::ApplyError> {
        self.record(format!("event {}", sandbox_id.as_str()))
    }

    async fn settle_failed_command(
        &self,
        _session: &mut mongodb::ClientSession,
        fence: u64,
        receipt: &layer2_core::sandbox::agent_io::AdmissionReceipt,
        hold: Option<&str>,
        _failure: &layer2_core::sandbox::agent_io::CommandFailure,
    ) -> Result<(), cma_core_store::sandbox_transactions::ApplyError> {
        self.record(format!(
            "command {} {fence} {hold:?}",
            receipt.envelope.command_id.0
        ))
    }
}

#[tokio::test]
async fn a_failed_child_writes_agent_event_and_command_in_order() {
    use cma_core_store::create_rollback::children::fail_agent;
    use layer2_core::sandbox::{
        agent_io::{CommandFailure, CommandFailureCode},
        TypedFailure,
    };

    let (parent, mut startup) = cold_startup();
    let cause = TypedFailure {
        class: "provider_failed".into(),
        detail: "provider could not finish startup".into(),
    };
    let command_failure = CommandFailure {
        code: CommandFailureCode::AgentUnavailable,
        at: "2026-09-05T00:31:00Z".into(),
    };
    let client = mongodb::Client::with_options(mongodb::options::ClientOptions::default()).unwrap();
    let mut session = client.start_session().await.unwrap();
    let agent = "agent agt_fixture";
    let event = "event sbx_lifecycle";
    let command = "command command-1 1 Some(\"hold-a\")";
    let mut receipt = super::command_row_authority::command().receipt;
    receipt.envelope.agent_id = startup.agent.id.clone();
    for (receipt, refused_at, expected) in [
        (None, 0, vec![agent, event]),
        (Some(receipt.clone()), 0, vec![agent, event, command]),
        (Some(receipt.clone()), 1, vec![agent]),
        (Some(receipt), 2, vec![agent, event]),
    ] {
        startup.hold = receipt.is_some().then(|| "hold-a".into());
        startup.receipt = receipt;
        let writes = RecordedWrites {
            refused_at,
            seen: Default::default(),
        };
        let written = fail_agent(
            &writes,
            &mut session,
            &parent,
            &startup,
            &cause,
            &command_failure,
            "settled",
        )
        .await;
        assert_eq!(written.is_ok(), refused_at == 0);
        assert_eq!(*writes.seen.lock().unwrap(), expected);
    }

    startup.lease.owner_member = "claiming-member".into();
    let writes = RecordedWrites {
        refused_at: 0,
        seen: Default::default(),
    };
    let refused = fail_agent(
        &writes,
        &mut session,
        &parent,
        &startup,
        &cause,
        &command_failure,
        "settled",
    )
    .await;
    assert!(refused.is_err());
    assert!(writes.seen.lock().unwrap().is_empty());
}
