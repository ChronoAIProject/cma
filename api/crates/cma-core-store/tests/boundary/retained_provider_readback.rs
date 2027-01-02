use cma_core_store::retained_provider_readback::{provider_filter, provider_row_matches};
use mongodb::bson::{doc, Bson};

#[test]
fn retained_provider_readback_keeps_original_counter_shape() {
    let current = doc! { "op_attempt": 2_i32, "runtime_generation": 7_i64 };
    assert!(provider_row_matches(&current, 2, 7));
    assert!(!provider_row_matches(&current, 3, 7));
    assert!(!provider_row_matches(&current, 2, 8));
    assert!(provider_row_matches(
        &doc! { "runtime_generation": 7_i32 },
        0,
        7,
    ));
    assert!(!provider_row_matches(&doc! {}, 0, 0));
    for invalid in [
        Bson::Null,
        Bson::Int64(-1),
        Bson::Double(0.0),
        Bson::String("0".into()),
    ] {
        assert!(!provider_row_matches(
            &doc! { "op_attempt": invalid.clone(), "runtime_generation": 7_i64 },
            0,
            7,
        ));
        assert!(!provider_row_matches(
            &doc! { "runtime_generation": invalid },
            0,
            0,
        ));
    }
    assert!(provider_row_matches(
        &doc! { "op_attempt": i64::from(u32::MAX), "runtime_generation": i64::MAX },
        u32::MAX,
        i64::MAX as u64,
    ));

    assert_eq!(
        provider_filter(doc! {"phase": "executing"}, doc! {"receipt": true}, doc! {}),
        doc! {"$and": [{"phase": "executing"}, {"receipt": true}, {}]},
    );
}

#[test]
fn retained_forward_permit_binds_provider_authority() {
    use cma_core_store::retained_provider_readback::{
        permit_action, read_forward_provider_permit, ExpectedProviderPermit,
    };
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};
    use mongodb::bson;

    let expected = ExpectedProviderPermit {
        operation_id: "original-op",
        action: permit_action(RuntimeTransitionAction::Resume),
        runtime_id: "retained-runtime",
        generation: Some(9),
        controller_uid: "original-controller",
    };
    let original = RuntimeTransitionPermit {
        runtime: RuntimeHandle("retained-runtime".into()),
        generation: 9,
        controller_uid: "original-controller".into(),
        resource_version: "v07".into(),
        operation_id: "original-op".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let wire = bson::serialize_to_document(&original).unwrap();
    let row = doc! {"op_runtime_transition_permit": &wire};
    assert_eq!(
        read_forward_provider_permit(&row, &expected).unwrap(),
        original
    );
    assert_eq!(
        read_forward_provider_permit(&doc! {}, &expected),
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(
        read_forward_provider_permit(
            &doc! {"op_runtime_transition_permit": "wrong shape"},
            &expected
        ),
        Err(SandboxStoreError::Conflict),
    );
    assert!(matches!(
        read_forward_provider_permit(
            &doc! {"op_runtime_transition_permit": {"generation": "malformed"}},
            &expected,
        ),
        Err(SandboxStoreError::Corrupt(_)),
    ));
    let changes: [fn(&mut RuntimeTransitionPermit); 6] = [
        |permit| permit.operation_id = "other-op".into(),
        |permit| permit.action = RuntimeTransitionAction::Suspend,
        |permit| permit.runtime = RuntimeHandle("other-runtime".into()),
        |permit| permit.generation = 10,
        |permit| permit.controller_uid = "other-controller".into(),
        |permit| permit.resource_version.clear(),
    ];
    for change in changes {
        let mut wrong = original.clone();
        change(&mut wrong);
        let row =
            doc! {"op_runtime_transition_permit": bson::serialize_to_document(&wrong).unwrap()};
        assert_eq!(
            read_forward_provider_permit(&row, &expected),
            Err(SandboxStoreError::Conflict),
        );
    }
    assert_eq!(
        read_forward_provider_permit(
            &row,
            &ExpectedProviderPermit {
                generation: None,
                ..expected
            }
        ),
        Err(SandboxStoreError::Conflict),
    );
}

#[test]
fn retained_runtime_image_is_an_exact_bson_string() {
    use cma_core_store::retained_provider_readback::provider_image_matches;

    assert!(provider_image_matches(
        &doc! {"runtime_image": "image-v1"},
        "image-v1",
    ));
    for row in [
        doc! {},
        doc! {"runtime_image": Bson::Null},
        doc! {"runtime_image": ["image-v1"]},
        doc! {"runtime_image": "IMAGE-V1"},
        doc! {"runtime_image": "image-v1 "},
    ] {
        assert!(!provider_image_matches(&row, "image-v1"));
    }
    assert!(provider_image_matches(&doc! {"runtime_image": ""}, ""));
}

#[test]
fn retained_revive_dispatch_preserves_the_bson_record() {
    use cma_core_store::retained_provider_readback::{
        decode_revive_dispatch, encode_revive_dispatch, ReviveBatchDispatch,
    };
    use layer3_adapter::wire::v4::RetainedDirectoryTombstone;

    let bare = doc! {
        "runtime_id": "runtime",
        "boot_id": "replacement",
        "home_identity": "home",
        "payload_sha256": "fingerprint",
    };
    let retained = ReviveBatchDispatch {
        runtime_id: "runtime".into(),
        boot_id: "replacement".into(),
        home_identity: "home".into(),
        payload_sha256: "fingerprint".into(),
        tombstones: Vec::new(),
    };
    assert_eq!(
        encode_revive_dispatch(&retained).unwrap(),
        Bson::Document(bare.clone()),
    );
    assert_eq!(
        decode_revive_dispatch(&Bson::Document(bare.clone())).unwrap(),
        retained,
    );

    let mut with_tombstone = bare.clone();
    with_tombstone.insert(
        "tombstones",
        vec![doc! {"home_identity": "home", "incarnation_id": "retired", "path": "agent-dir"}],
    );
    let mut with_entry = retained.clone();
    with_entry.tombstones.push(RetainedDirectoryTombstone {
        home_identity: "home".into(),
        incarnation_id: "retired".into(),
        path: "agent-dir".into(),
    });
    assert_eq!(
        encode_revive_dispatch(&with_entry).unwrap(),
        Bson::Document(with_tombstone.clone()),
    );
    assert_eq!(
        decode_revive_dispatch(&Bson::Document(with_tombstone)).unwrap(),
        with_entry,
    );

    let mut empty = bare.clone();
    empty.insert("tombstones", Vec::<Bson>::new());
    assert_eq!(
        decode_revive_dispatch(&Bson::Document(empty)).unwrap(),
        retained,
    );
    let mut null = bare.clone();
    null.insert("tombstones", Bson::Null);
    let mut unknown = bare.clone();
    unknown.insert("replacement_generation", 7);
    let mut missing = bare;
    missing.remove("boot_id");
    for invalid in [Bson::Null, null.into(), unknown.into(), missing.into()] {
        assert!(decode_revive_dispatch(&invalid).is_err());
    }
}

#[test]
fn revive_publication_requires_the_exact_retained_dispatch() {
    use cma_core_store::retained_provider_readback::rules::{
        revive_publication_matches, ExpectedRevivePublication, RevivePublication,
    };

    let observed = RevivePublication {
        payload: "dispatch",
        runtime: "retained-runtime",
        boot: "new-boot",
        generation: 12,
        image: Some("retained-image"),
        home: "retained-home",
    };
    let expected = ExpectedRevivePublication {
        payload: "dispatch",
        runtime: "retained-runtime",
        previous_boot: Some("old-boot"),
        generation: 12,
        image: "retained-image",
        home: Some("retained-home"),
    };
    assert!(revive_publication_matches(&observed, &expected));
    assert!(revive_publication_matches(
        &observed,
        &ExpectedRevivePublication {
            previous_boot: None,
            ..expected
        },
    ));

    for wrong in [
        RevivePublication {
            payload: "different-dispatch",
            ..observed
        },
        RevivePublication {
            runtime: "different-runtime",
            ..observed
        },
        RevivePublication {
            boot: "old-boot",
            ..observed
        },
        RevivePublication {
            generation: 11,
            ..observed
        },
        RevivePublication {
            image: Some("changed-image"),
            ..observed
        },
        RevivePublication {
            image: None,
            ..observed
        },
        RevivePublication {
            home: "different-home",
            ..observed
        },
    ] {
        assert!(!revive_publication_matches(&wrong, &expected));
    }
    assert!(!revive_publication_matches(
        &observed,
        &ExpectedRevivePublication {
            home: None,
            ..expected
        },
    ));
}

#[test]
fn settled_loss_rollback_preserves_evidence_paths() {
    use cma_core_store::retained_provider_readback::rules::{
        dispatched_loss_rollback_matches, loss_rollback_path, unlaunched_loss_rollback_matches,
        DispatchedLossRollback, LossRollbackPath, PermitAction, UnlaunchedLossRollback,
    };

    let phase = Some("fencing_rollback");
    for (dispatch, permit, suspend) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        assert!(matches!(
            loss_rollback_path(phase, Some(""), dispatch, permit, suspend),
            LossRollbackPath::Dispatched,
        ));
    }
    assert!(matches!(
        loss_rollback_path(phase, Some(""), false, false, false),
        LossRollbackPath::Unlaunched,
    ));
    assert!(matches!(
        loss_rollback_path(phase, None, true, true, true),
        LossRollbackPath::Refused,
    ));
    assert!(matches!(
        loss_rollback_path(Some("executing"), Some("receipt"), false, false, false),
        LossRollbackPath::Refused,
    ));

    let unlaunched = UnlaunchedLossRollback {
        cause: Some("deadline"),
        stored_image: Some("image"),
        source_image: "image",
        source_generation: Some(4),
        home_generation: 4,
        high_water: 5,
    };
    assert!(unlaunched_loss_rollback_matches(&unlaunched));
    for wrong in [
        UnlaunchedLossRollback {
            cause: Some("effect_refused"),
            ..unlaunched
        },
        UnlaunchedLossRollback {
            stored_image: None,
            ..unlaunched
        },
        UnlaunchedLossRollback {
            stored_image: Some("foreign"),
            ..unlaunched
        },
        UnlaunchedLossRollback {
            source_generation: None,
            ..unlaunched
        },
        UnlaunchedLossRollback {
            source_generation: Some(3),
            ..unlaunched
        },
        UnlaunchedLossRollback {
            high_water: 4,
            ..unlaunched
        },
    ] {
        assert!(!unlaunched_loss_rollback_matches(&wrong));
    }

    let dispatched = || DispatchedLossRollback {
        high_water: 5,
        stopped_generation: Some(5),
        stopped_boot: None,
        stopped_runtime: "runtime",
        home_generation: 5,
        home_identity: "home",
        dispatch_home: "home",
        dispatch_boot: "replacement",
        dispatch_runtime: "runtime",
        permit_runtime: "runtime",
        permit_action: PermitAction::Resume,
        permit_generation: 4,
    };
    assert!(dispatched_loss_rollback_matches(&dispatched()));
    for wrong in [
        DispatchedLossRollback {
            stopped_generation: None,
            ..dispatched()
        },
        DispatchedLossRollback {
            stopped_boot: Some("replacement"),
            ..dispatched()
        },
        DispatchedLossRollback {
            home_generation: 4,
            ..dispatched()
        },
        DispatchedLossRollback {
            dispatch_home: "foreign",
            ..dispatched()
        },
        DispatchedLossRollback {
            dispatch_boot: "",
            ..dispatched()
        },
        DispatchedLossRollback {
            stopped_runtime: "foreign",
            ..dispatched()
        },
        DispatchedLossRollback {
            permit_runtime: "foreign",
            ..dispatched()
        },
        DispatchedLossRollback {
            permit_action: PermitAction::Suspend,
            ..dispatched()
        },
        DispatchedLossRollback {
            permit_generation: 5,
            ..dispatched()
        },
    ] {
        assert!(!dispatched_loss_rollback_matches(&wrong));
    }
}

#[test]
fn revive_credential_generation_requires_the_exact_successor() {
    use cma_core_store::retained_provider_readback::rules::revive_credential_generation_matches;

    assert!(revive_credential_generation_matches(7, 8));
    assert!(!revive_credential_generation_matches(7, 7));
    assert!(!revive_credential_generation_matches(7, 9));
    assert!(revive_credential_generation_matches(u64::MAX - 1, u64::MAX));
    assert!(!revive_credential_generation_matches(u64::MAX, 0));
    assert!(!revive_credential_generation_matches(u64::MAX, u64::MAX));
}

#[test]
fn revive_source_requires_exact_retained_provider_authority() {
    use cma_core_store::retained_provider_readback::rules::{
        revive_source_authority_matches, ProviderClaimVersion, RetainedReviveSource,
        ReviveAllocation,
    };

    let claim = ProviderClaimVersion {
        uid: "claim",
        resource_version: "006",
    };
    let retained = RetainedReviveSource {
        allocation_id: "allocation",
        runtime_present: false,
        generation_high_water: 9,
        binding_generation: Some(8),
        home_source_generation: 8,
        claim,
        controller_uid: "controller",
    };
    let requested = ReviveAllocation {
        allocation_id: "allocation",
        generation: 9,
        claim: Some(claim),
        controller_uid: None,
    };
    assert!(revive_source_authority_matches(&retained, &requested));
    assert!(revive_source_authority_matches(
        &retained,
        &ReviveAllocation {
            controller_uid: Some("controller"),
            ..requested
        },
    ));
    for wrong in [
        ReviveAllocation {
            allocation_id: "foreign",
            ..requested
        },
        ReviveAllocation {
            generation: 8,
            ..requested
        },
        ReviveAllocation {
            claim: None,
            ..requested
        },
        ReviveAllocation {
            claim: Some(ProviderClaimVersion {
                uid: "foreign",
                ..claim
            }),
            ..requested
        },
        ReviveAllocation {
            claim: Some(ProviderClaimVersion {
                resource_version: "6",
                ..claim
            }),
            ..requested
        },
        ReviveAllocation {
            controller_uid: Some("foreign"),
            ..requested
        },
    ] {
        assert!(!revive_source_authority_matches(&retained, &wrong));
    }
    for wrong in [
        RetainedReviveSource {
            runtime_present: true,
            ..retained
        },
        RetainedReviveSource {
            binding_generation: None,
            ..retained
        },
        RetainedReviveSource {
            binding_generation: Some(9),
            home_source_generation: 9,
            ..retained
        },
    ] {
        assert!(!revive_source_authority_matches(&wrong, &requested));
    }
}

#[test]
fn pause_source_requires_exact_retained_provider_authority() {
    use cma_core_store::retained_provider_readback::rules::{
        pause_source_authority_matches, PauseReplayTarget, RetainedPauseSource,
    };

    let retained = RetainedPauseSource {
        runtime_id: "runtime",
        boot_id: Some("boot"),
        home_identity: "home",
        binding_generation: Some(7),
        generation_high_water: 7,
        runtime_image: "image",
        stored_image: Some("image"),
    };
    let target = PauseReplayTarget {
        runtime_id: "runtime",
        boot_id: "boot",
        home_identity: "home",
        generation: 7,
    };
    assert!(pause_source_authority_matches(&retained, &target));
    for wrong in [
        PauseReplayTarget {
            runtime_id: "foreign",
            ..target
        },
        PauseReplayTarget {
            boot_id: "replacement",
            ..target
        },
        PauseReplayTarget {
            home_identity: "foreign",
            ..target
        },
        PauseReplayTarget {
            generation: 8,
            ..target
        },
    ] {
        assert!(!pause_source_authority_matches(&retained, &wrong));
    }
    for wrong in [
        RetainedPauseSource {
            boot_id: None,
            ..retained
        },
        RetainedPauseSource {
            binding_generation: None,
            ..retained
        },
        RetainedPauseSource {
            generation_high_water: 8,
            ..retained
        },
        RetainedPauseSource {
            stored_image: None,
            ..retained
        },
        RetainedPauseSource {
            stored_image: Some("changed"),
            ..retained
        },
    ] {
        assert!(!pause_source_authority_matches(&wrong, &target));
    }
}

#[test]
fn a_renewal_names_the_exact_successor_generation() {
    use cma_core_store::retained_provider_readback::{
        rules::next_credential_generation, ReviveCredentialRenewal,
    };
    use layer2_core::sandbox::store::SandboxStoreError;

    assert_eq!(next_credential_generation(0), Some(1));
    assert_eq!(next_credential_generation(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(next_credential_generation(u64::MAX), None);

    let mut sandbox = super::legacy_receipts::sandbox("sbx-renewal");
    sandbox.credential.key_generation = 7;
    let renewal = ReviveCredentialRenewal::for_next_generation(&sandbox).unwrap();
    let stored = mongodb::bson::serialize_to_document(&renewal).unwrap();
    assert_eq!(stored.get_i64("generation").unwrap(), 8);
    sandbox.credential.key_generation = u64::MAX;
    assert!(matches!(
        ReviveCredentialRenewal::for_next_generation(&sandbox),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn admitted_renewal_keeps_the_record_and_scope_order() {
    use cma_core_store::retained_provider_readback::ReviveCredentialRenewal;
    use layer2_core::sandbox::store::SandboxStoreError;

    let mut sandbox = super::legacy_receipts::sandbox("sbx-renewal-read");
    sandbox.credential.key_generation = 7;
    let renewal = ReviveCredentialRenewal::for_next_generation(&sandbox).unwrap();
    let encoded = mongodb::bson::serialize_to_document(&renewal).unwrap();
    for row in [doc! {}, doc! { "op_revive_credential_renewal": Bson::Null }] {
        assert_eq!(
            ReviveCredentialRenewal::admitted(&row, &sandbox).unwrap(),
            None
        );
    }
    assert_eq!(
        ReviveCredentialRenewal::admitted(
            &doc! { "op_revive_credential_renewal": &encoded },
            &sandbox
        )
        .unwrap(),
        Some(8),
    );
    let mut stale = encoded.clone();
    stale.insert("generation", 9_i64);
    let mut wrong_scope = encoded;
    wrong_scope.insert("scope_sha256", "other-scope");
    for invalid in [stale, wrong_scope] {
        assert!(matches!(
            ReviveCredentialRenewal::admitted(
                &doc! { "op_revive_credential_renewal": invalid },
                &sandbox
            ),
            Err(SandboxStoreError::Conflict),
        ));
    }
    assert!(matches!(
        ReviveCredentialRenewal::admitted(
            &doc! { "op_revive_credential_renewal": "wrong shape" },
            &sandbox
        ),
        Err(SandboxStoreError::Corrupt(_)),
    ));
}

#[test]
fn renewal_fingerprint_uses_the_exact_original_scope_tuple() {
    use cma_core_store::retained_provider_readback::ReviveCredentialRenewal;
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialSource,
        SandboxServiceGrant, SandboxServiceScopeRevision, ServiceConnectionSelection,
    };
    use layer2_core::ServiceId;

    let mut sandbox = retained_source();
    let initial = ServiceConnectionSelection {
        service: ServiceId::new("github"),
        connection_id: "initial".into(),
    };
    sandbox.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: initial.clone(),
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "fixture/repository".into(),
        },
    };
    sandbox.credential.key_generation = 7;
    sandbox.credential.reaches = ["github", "b", "b"].map(ServiceId::new).to_vec();
    let at = "2026-01-01T00:00:00Z";
    sandbox.credential.service_grants = [6, 4].map(|floor| SandboxServiceGrant {
        services: ["a", "b"].map(ServiceId::new).to_vec(),
        authorized_by: sandbox.owner.clone(),
        authorized_at: at.into(),
        credential_generation_floor: floor,
    }).to_vec();
    let fingerprint = |sandbox: &layer2_core::sandbox::Sandbox| {
        let renewal = ReviveCredentialRenewal::for_next_generation(sandbox).unwrap();
        mongodb::bson::serialize_to_document(&renewal).unwrap()
            .get_str("scope_sha256").unwrap().to_owned()
    };
    let legacy = layer2_core::profiles::content_digest(&(
        &sandbox.credential.source,
        ["a", "b", "github"].map(ServiceId::new).to_vec(),
        Some(&initial),
        4_u64,
    )).unwrap();
    assert_eq!(fingerprint(&sandbox), legacy);

    sandbox.credential.service_scope = Some(SandboxServiceScopeRevision {
        revision: 2,
        services: ["b", "a", "b", ""].map(ServiceId::new).to_vec(),
        connection: None,
        authorized_by: sandbox.owner.clone(),
        authorized_at: at.into(),
        credential_generation_floor: 0,
        runtime: sandbox.runtime.as_ref().unwrap().clone(),
        runtime_services: vec![ServiceId::new("old-runtime-service")],
    });
    let current = layer2_core::profiles::content_digest(&(
        &sandbox.credential.source,
        ["b", "a", "b", ""].map(ServiceId::new).to_vec(),
        None::<&ServiceConnectionSelection>,
        0_u64,
    )).unwrap();
    assert_eq!(fingerprint(&sandbox), current);
    assert_ne!(current, legacy);
}

#[test]
fn loss_rollback_evidence_needs_every_record_of_its_path() {
    use cma_core_store::retained_provider_readback::rules::{
        loss_rollback_evidence, LossRollbackEvidence, LossRollbackPath,
    };
    let (source, home, dispatch, permit) = (Some(1), Some(2), Some(3), Some(4));

    assert!(matches!(
        loss_rollback_evidence(
            LossRollbackPath::Unlaunched,
            source,
            home,
            None::<u8>,
            None::<u8>
        ),
        LossRollbackEvidence::Unlaunched { source: 1, home: 2 }
    ));
    assert!(matches!(
        loss_rollback_evidence(LossRollbackPath::Dispatched, source, home, dispatch, permit),
        LossRollbackEvidence::Dispatched {
            source: 1,
            home: 2,
            dispatch: 3,
            permit: 4
        }
    ));
    for (path, source, home, dispatch, permit) in [
        (LossRollbackPath::Refused, source, home, dispatch, permit),
        (LossRollbackPath::Unlaunched, None, home, dispatch, permit),
        (LossRollbackPath::Unlaunched, source, None, dispatch, permit),
        (LossRollbackPath::Dispatched, None, home, dispatch, permit),
        (LossRollbackPath::Dispatched, source, None, dispatch, permit),
        (LossRollbackPath::Dispatched, source, home, None, permit),
        (LossRollbackPath::Dispatched, source, home, dispatch, None),
    ] {
        assert!(matches!(
            loss_rollback_evidence(path, source, home, dispatch, permit),
            LossRollbackEvidence::Incomplete
        ));
    }
}

fn retained_native_home(sandbox_id: &str) -> layer2_core::sandbox::SandboxHome {
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
    use layer3_adapter::agent_sandbox::*;
    use layer3_adapter::{
        HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
        RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
    };

    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "fixture-storage".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home =
        SandboxHome::reserve(&layer2_core::SandboxId(sandbox_id.into()), policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority("native-vct-empty-v1", &["fixture", "default", "runtime"])
            .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: format!("example.invalid/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.to_string(),
                        ),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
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
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            claim,
            "sandbox-uid".into(),
            "storage-uid".into(),
        ))),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "storage-uid".into(),
    })
    .unwrap();
    home
}

fn retained_source() -> layer2_core::sandbox::Sandbox {
    use layer2_core::sandbox::{RuntimeBinding, SandboxHomeRecovery};
    let mut sandbox = super::legacy_receipts::sandbox("sbx-retained");
    let home = retained_native_home("sbx-retained");
    let home_identity = home.attachment().unwrap().identity().unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.lifecycle.runtime_generation_high_water = 7;
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity,
        source_generation: 7,
        resume_pause: None,
    }));
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(7),
        bound_at: "2026-01-01T00:00:00Z".into(),
    });
    sandbox
}

#[test]
fn verified_revive_source_returns_only_the_original_binding() {
    use cma_core_store::retained_provider_readback::verified_revive_source;
    use layer2_core::sandbox::store::SandboxStoreError;

    let mut sandbox = retained_source();
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    let original = sandbox.lifecycle.suspended_runtime.as_deref().unwrap();
    let row = doc! {"runtime_image": "image"};
    assert!(std::ptr::eq(
        verified_revive_source(&sandbox, &row).unwrap(),
        original
    ));
    for wrong in [
        doc! {},
        doc! {"runtime_image": Bson::Int32(1)},
        doc! {"runtime_image": "other"},
    ] {
        assert!(matches!(
            verified_revive_source(&sandbox, &wrong),
            Err(SandboxStoreError::RetainedRuntimeUnverified),
        ));
    }
    sandbox.lifecycle.suspended_runtime = None;
    assert!(matches!(
        verified_revive_source(&sandbox, &row),
        Err(SandboxStoreError::RetainedRuntimeUnverified),
    ));
}

#[test]
fn settled_loss_rollback_decodes_dispatch_before_permit() {
    use cma_core_store::retained_provider_readback::{settled_loss_rollback, ReviveBatchDispatch};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};
    use mongodb::bson;

    let mut sandbox = retained_source();
    let mut runtime = sandbox.runtime.take().unwrap();
    runtime.boot_id = None;
    sandbox.lifecycle.suspended_runtime = Some(Box::new(runtime));
    sandbox.lifecycle.runtime_generation_high_water = 8;
    let unlaunched = doc! {
        "op_committed_phase": "fencing_rollback",
        "op_revive_rollback_sha256": "settled",
        "op_rollback_cause": "deadline",
        "runtime_image": "image",
    };
    assert!(settled_loss_rollback(&sandbox, &unlaunched).unwrap());
    let mut missing_permit = unlaunched.clone();
    missing_permit.insert("op_revive_dispatch", Bson::Int32(1));
    assert!(!settled_loss_rollback(&sandbox, &missing_permit).unwrap());

    sandbox
        .lifecycle
        .suspended_runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(8);
    let recovery = sandbox.lifecycle.home_recovery.as_mut().unwrap();
    recovery.source_generation = 8;
    let dispatch = doc! {
        "runtime_id": "runtime", "boot_id": "replacement", "home_identity": &recovery.home_identity,
        "payload_sha256": "dispatch",
    };
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle("runtime".into()),
        generation: 7,
        controller_uid: "controller".into(),
        resource_version: "version".into(),
        operation_id: "operation".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let mut dispatched = unlaunched;
    dispatched.insert("op_revive_dispatch", dispatch);
    dispatched.insert(
        "op_runtime_transition_permit",
        bson::serialize_to_bson(&permit).unwrap(),
    );
    assert!(settled_loss_rollback(&sandbox, &dispatched).unwrap());

    let broken_dispatch = Bson::Int32(1);
    let expected = bson::deserialize_from_bson::<ReviveBatchDispatch>(broken_dispatch.clone())
        .unwrap_err()
        .to_string();
    dispatched.insert("op_revive_dispatch", broken_dispatch);
    dispatched.insert("op_runtime_transition_permit", Bson::Null);
    assert!(matches!(
        settled_loss_rollback(&sandbox, &dispatched),
        Err(SandboxStoreError::Corrupt(message)) if message == expected,
    ));
}

#[test]
fn a_pause_source_needs_a_valid_retained_home() {
    use cma_core_store::retained_provider_readback::{
        check_pause_provider_source, PauseReplayTarget,
    };
    use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, SandboxRecoveryPause};

    let sandbox = retained_source();
    let row = doc! { "runtime_image": "image" };
    let identity = sandbox
        .lifecycle
        .home_recovery
        .as_ref()
        .unwrap()
        .home_identity
        .clone();
    let target = PauseReplayTarget {
        runtime_id: "runtime",
        boot_id: "boot",
        home_identity: &identity,
        generation: 7,
    };
    assert_eq!(
        check_pause_provider_source(&sandbox, &row, &target)
            .unwrap()
            .runtime_id,
        "runtime"
    );
    assert!(std::ptr::eq(
        check_pause_provider_source(&sandbox, &row, &target).unwrap(),
        sandbox.runtime.as_ref().unwrap(),
    ));
    assert!(matches!(
        check_pause_provider_source(&sandbox, &doc! {"runtime_image": "other"}, &target),
        Err(SandboxStoreError::Conflict),
    ));
    let refused = |change: fn(&mut Sandbox)| {
        let mut changed = sandbox.clone();
        change(&mut changed);
        assert!(matches!(
            check_pause_provider_source(&changed, &row, &target),
            Err(SandboxStoreError::Conflict)
        ));
    };
    refused(|sandbox| sandbox.runtime = None);
    refused(|sandbox| sandbox.lifecycle.home_recovery = None);
    refused(|sandbox| sandbox.lifecycle.home = None);
    refused(|sandbox| sandbox.lifecycle.home.as_mut().unwrap().released = true);
    refused(|sandbox| {
        sandbox
            .lifecycle
            .home_recovery
            .as_mut()
            .unwrap()
            .source_generation = 0
    });
    refused(|sandbox| {
        sandbox
            .lifecycle
            .home_recovery
            .as_mut()
            .unwrap()
            .source_generation = 8
    });
    refused(|sandbox| {
        sandbox
            .lifecycle
            .home_recovery
            .as_mut()
            .unwrap()
            .resume_pause = Some(SandboxRecoveryPause {
            notice: Some(String::new()),
        })
    });
}

#[test]
fn a_revive_source_needs_a_retained_claim_and_a_valid_home() {
    use cma_core_store::retained_provider_readback::{
        check_revive_provider_source, ProviderClaimVersion, ReviveAllocation,
    };
    use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};

    let mut sandbox = retained_source();
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox.lifecycle.runtime_generation_high_water = 8;
    let row = doc! { "runtime_image": "image" };
    let requested = ReviveAllocation {
        allocation_id: "sbx-retained",
        generation: 8,
        claim: Some(ProviderClaimVersion {
            uid: "claim-uid",
            resource_version: "1",
        }),
        controller_uid: Some("sandbox-uid"),
    };
    check_revive_provider_source(&sandbox, &row, &requested).unwrap();
    assert!(matches!(
        check_revive_provider_source(&sandbox, &doc! { "runtime_image": "other" }, &requested),
        Err(SandboxStoreError::RetainedRuntimeUnverified)
    ));
    let refused = |change: fn(&mut Sandbox)| {
        let mut changed = sandbox.clone();
        change(&mut changed);
        assert!(matches!(
            check_revive_provider_source(&changed, &row, &requested),
            Err(SandboxStoreError::Conflict)
        ));
    };
    refused(|sandbox| sandbox.lifecycle.home_recovery = None);
    refused(|sandbox| sandbox.lifecycle.home = None);
    refused(|sandbox| sandbox.lifecycle.home.as_mut().unwrap().receipt = None);
    refused(|sandbox| {
        sandbox
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .receipt
            .as_mut()
            .unwrap()
            .native_authority = None;
    });
    assert!(matches!(
        check_revive_provider_source(
            &sandbox,
            &row,
            &ReviveAllocation {
                controller_uid: Some("foreign-controller"),
                ..requested
            }
        ),
        Err(SandboxStoreError::Conflict),
    ));
    refused(|sandbox| sandbox.lifecycle.home.as_mut().unwrap().released = true);
    refused(|sandbox| {
        let home = sandbox.lifecycle.home.as_mut().unwrap();
        home.native_pool.as_mut().unwrap().cleaned = true
    });
    refused(|sandbox| {
        let home = sandbox.lifecycle.home.as_mut().unwrap();
        home.native_pool.as_mut().unwrap().claim = None
    });
    refused(|sandbox| {
        let home = sandbox.lifecycle.home.as_mut().unwrap();
        let claim = home.native_pool.as_mut().unwrap().claim.as_mut().unwrap();
        claim.request.runtime_generation = 2
    });
    refused(|sandbox| {
        sandbox
            .lifecycle
            .home_recovery
            .as_mut()
            .unwrap()
            .home_identity = "other".into()
    });
}

#[test]
fn each_runtime_transition_keeps_its_permit_action() {
    use cma_core_store::retained_provider_readback::{permit_action, rules::PermitAction};
    use layer3_adapter::RuntimeTransitionAction;
    assert!(matches!(
        permit_action(RuntimeTransitionAction::Resume),
        PermitAction::Resume
    ));
    assert!(matches!(
        permit_action(RuntimeTransitionAction::Suspend),
        PermitAction::Suspend
    ));
}

#[test]
fn fresh_revive_resume_requires_the_same_provider_version_and_empty_dispatch() {
    use cma_core_store::retained_provider_readback::rules::PermitAction;
    use cma_core_store::retained_provider_readback::{
        check_revive_resume_slot, ExpectedProviderPermit,
    };
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle("runtime".into()),
        generation: 7,
        controller_uid: "controller".into(),
        resource_version: "v7".into(),
        operation_id: "resume".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let changed = RuntimeTransitionPermit {
        resource_version: "v8".into(),
        ..permit.clone()
    };
    let suspend = RuntimeTransitionPermit {
        action: RuntimeTransitionAction::Suspend,
        ..permit.clone()
    };
    let expected = ExpectedProviderPermit {
        operation_id: "resume",
        action: PermitAction::Resume,
        runtime_id: "runtime",
        generation: Some(7),
        controller_uid: "controller",
    };
    let encoded = mongodb::bson::serialize_to_bson(&permit).unwrap();
    let row = doc! { "op_runtime_transition_permit": encoded };
    assert!(check_revive_resume_slot(&row, &expected, &permit).is_ok());
    for wrong in [
        ExpectedProviderPermit {
            operation_id: "foreign",
            action: PermitAction::Resume,
            ..expected
        },
        ExpectedProviderPermit {
            runtime_id: "foreign",
            action: PermitAction::Resume,
            ..expected
        },
        ExpectedProviderPermit {
            controller_uid: "foreign",
            action: PermitAction::Resume,
            ..expected
        },
        ExpectedProviderPermit {
            generation: None,
            action: PermitAction::Resume,
            ..expected
        },
        ExpectedProviderPermit {
            action: PermitAction::Suspend,
            ..expected
        },
    ] {
        assert!(matches!(
            check_revive_resume_slot(&row, &wrong, &permit),
            Err(SandboxStoreError::Conflict)
        ));
    }
    assert!(matches!(
        check_revive_resume_slot(
            &doc! { "op_runtime_transition_permit": "resume" },
            &expected,
            &permit
        ),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        check_revive_resume_slot(
            &doc! { "op_runtime_transition_permit": doc! { "runtime": 7 } },
            &expected,
            &permit
        ),
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        check_revive_resume_slot(&row, &expected, &changed),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        check_revive_resume_slot(&row, &expected, &suspend),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        check_revive_resume_slot(&doc! {}, &expected, &permit),
        Err(SandboxStoreError::Conflict)
    ));
    for field in ["op_revive_dispatch", "op_revive_rollback_suspend_permit"] {
        let mut row = row.clone();
        row.insert(field, Bson::Null);
        assert!(matches!(
            check_revive_resume_slot(&row, &expected, &permit),
            Err(SandboxStoreError::Conflict)
        ));
    }
}

#[test]
fn the_permit_view_keeps_all_provider_coordinates() {
    use cma_core_store::retained_provider_readback::rules::{provider_permit_view, PermitAction};
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle("runtime".into()),
        generation: u64::MAX,
        controller_uid: "controller".into(),
        resource_version: "version".into(),
        operation_id: "operation".into(),
        action: RuntimeTransitionAction::Suspend,
    };
    let view = provider_permit_view(&permit);
    assert_eq!(view.runtime_id, "runtime");
    assert_eq!(view.generation, u64::MAX);
    assert_eq!(view.controller_uid, "controller");
    assert_eq!(view.resource_version, "version");
    assert_eq!(view.operation_id, "operation");
    assert!(matches!(view.action, PermitAction::Suspend));
    let resume = RuntimeTransitionPermit {
        action: RuntimeTransitionAction::Resume,
        ..permit
    };
    assert!(matches!(provider_permit_view(&resume).action, PermitAction::Resume));
}

#[test]
fn the_forward_request_keeps_the_original_optional_generation() {
    use cma_core_store::retained_provider_readback::rules::{expected_forward_permit, PermitAction};
    use layer3_adapter::RuntimeTransitionAction;

    let expected = expected_forward_permit(
        "resume", RuntimeTransitionAction::Resume, "runtime", None, "controller",
    );
    assert_eq!(expected.operation_id, "resume");
    assert_eq!(expected.runtime_id, "runtime");
    assert_eq!(expected.controller_uid, "controller");
    assert_eq!(expected.generation, None);
    assert!(matches!(expected.action, PermitAction::Resume));
    let pause = expected_forward_permit(
        "suspend", RuntimeTransitionAction::Suspend, "runtime", Some(u64::MAX), "controller",
    );
    assert_eq!(pause.generation, Some(u64::MAX));
    assert!(matches!(pause.action, PermitAction::Suspend));
}

#[test]
fn issued_revive_material_requires_exact_generation_and_later_expiry() {
    use cma_core_store::retained_provider_readback::rules::issued_revive_credential_matches;

    assert!(!issued_revive_credential_matches(
        7, 8, || panic!("material must be skipped"), || panic!("expiry must be skipped"), 1_999
    ));
    assert!(!issued_revive_credential_matches(
        7, 7, || false, || panic!("expiry must be skipped"), 1_999
    ));
    assert!(!issued_revive_credential_matches(7, 7, || true, || None, 1_999));
    assert!(!issued_revive_credential_matches(7, 7, || true, || Some(1), 1_999));
    assert!(!issued_revive_credential_matches(7, 7, || true, || Some(2), -1));
    assert!(issued_revive_credential_matches(7, 7, || true, || Some(2), 1_999));
}
