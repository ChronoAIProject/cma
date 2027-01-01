use cma_core_store::{
    create_rollback::create_allocation_dispatch::{
        cold_allocation_dispatch, cold_allocation_dispatch_forms,
        journaled_cold_allocation_dispatch,
        rules::{
            claim_cleanup_update, cleanup_claim_uid_matches, cold_allocation_name_matches,
            cold_allocation_target, fenced_post_custody_matches, fenced_post_phase_is_open,
            fenced_post_runtime, provider_journal_record_matches, provider_journal_slot,
            provider_live_authority, provider_post_identity_matches, provider_post_read,
            provider_post_replay, provider_receipt_authority, provider_receipt_matches,
            provider_receipt_update, provider_receipt_write, provider_send_update,
            send_acknowledgement, send_phase_is_open, AllocationIdentity, ColdDispatch,
            FencedPostCustody, JournalSlot, ProviderPostIdentity, ProviderPostReplay,
            ProviderReceiptObservation, ProviderReceiptWrite, ProviderSendObservation,
            ReceiptEquality, SendAcknowledgement,
        },
    },
    CoreStore,
};
use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use layer2_core::{
    sandbox::{lifecycle::OpExecPhase, store::SandboxStoreError},
    SandboxId,
};
use mongodb::{
    bson::{deserialize_from_document, doc},
    Client,
};

fn context() -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sbx-journal".into()),
        resource: OperationResource::Sandbox,
        lease: deserialize_from_document(doc! {
            "op_id": "create-journal",
            "op_kind": "provision_sandbox",
            "op_fence": 8_i64,
            "admitted_fence": 6_i64,
            "owner_member": "member-a",
            "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64,
            "phase": "fencing_rollback",
        })
        .unwrap(),
        owner_epoch: 9,
        runtime_generation: 7,
        attempt: 3,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "sbx-sbx-journal".into(),
            claim: None,
            controller: None,
        },
    }
}

#[test]
fn create_dispatch_markers_retain_origin_and_bson_width() {
    let mut context = context();
    let plain = doc! {
        "op_id": "create-journal", "origin_fence": 6_i64,
        "allocation_id": "sbx-sbx-journal", "runtime_generation": 7_i64,
    };
    let journaled = doc! {
        "op_id": "create-journal", "origin_fence": 6_i64,
        "allocation_id": "sbx-sbx-journal", "runtime_generation": 7_i64,
        "provider_post_version": 1_i32,
    };
    assert_eq!(cold_allocation_dispatch(&context).unwrap(), plain);
    assert_eq!(
        journaled_cold_allocation_dispatch(&context).unwrap(),
        journaled
    );
    assert_eq!(
        cold_allocation_dispatch_forms(&context).unwrap(),
        [plain, journaled]
    );
    context.runtime_generation = 0;
    assert!(matches!(
        cold_allocation_dispatch_forms(&context),
        Err(
            layer2_core::sandbox::store::SandboxStoreError::InvalidTransaction(
                "invalid cold allocation dispatch",
            )
        ),
    ));
}

#[test]
fn only_an_unclaimed_allocation_of_the_sandbox_is_cold() {
    let own = context();
    let named = |ctx: &OperationContext| {
        cold_allocation_target(&ctx.resource, &ctx.quiescence_target).map(str::to_owned)
    };
    assert_eq!(named(&own).as_deref(), Some("sbx-sbx-journal"));

    let version = || ProviderObjectVersion {
        uid: "uid".into(),
        resource_version: "7".into(),
    };
    let allocation = |claim, controller| QuiescenceTarget::Allocation {
        allocation_id: "sbx-sbx-journal".into(),
        claim,
        controller,
    };
    let targets = [
        allocation(Some(version()), None),
        allocation(None, Some(version())),
        QuiescenceTarget::RetainedRuntime {
            runtime_id: "sbx-sbx-journal".into(),
            boot_id: "boot".into(),
            home_identity: "home".into(),
        },
    ];
    let resources = [
        OperationResource::Workspace("sbx-journal".into()),
        OperationResource::Agent("sbx-journal".into()),
    ];
    let foreign = targets
        .into_iter()
        .map(|quiescence_target| OperationContext {
            quiescence_target,
            ..context()
        })
        .chain(resources.into_iter().map(|resource| OperationContext {
            resource,
            ..context()
        }));
    for ctx in foreign {
        assert_eq!(named(&ctx), None);
        // The real encoder refuses the same operation.
        assert!(matches!(
            cold_allocation_dispatch(&ctx),
            Err(SandboxStoreError::InvalidTransaction(
                "invalid cold allocation dispatch"
            ))
        ));
    }
}

#[test]
fn cold_allocation_names_require_exact_sandbox_identity() {
    let mut context = context();
    context.sandbox_id = SandboxId("sbx-é".into());
    let allocation = layer2_core::operation_keys::DeterministicKeyTree::runtime_allocation_name(
        context.sandbox_id.as_str(),
    );
    assert_eq!(allocation, "sbx-sbx-é");
    assert!(cold_allocation_name_matches(
        "sbx-é".as_bytes(),
        allocation.as_bytes()
    ));
    for wrong in ["sbx-sbx-e", "sbx-sbx-é-extra", "sbx-é", "svc-sbx-é"] {
        assert!(!cold_allocation_name_matches(
            "sbx-é".as_bytes(),
            wrong.as_bytes()
        ));
    }
    assert!(cold_allocation_name_matches(b"", b"sbx-"));
    context.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: allocation,
        claim: None,
        controller: None,
    };
    assert!(cold_allocation_dispatch_forms(&context).is_ok());
    context.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "sbx-foreign".into(),
        claim: None,
        controller: None,
    };
    assert!(cold_allocation_dispatch_forms(&context).is_err());
}

#[test]
fn create_dispatch_refuses_context_before_width_and_origin_before_generation() {
    let mut context = context();
    let original_lease = context.lease.clone();
    context.lease = deserialize_from_document(doc! {
        "op_id": "create-journal",
        "op_kind": "provision_sandbox",
        "op_fence": 8_i64,
        "owner_member": "member-a",
        "lease_until_ms": 100_i64,
        "deadline_at_ms": 200_i64,
        "phase": "fencing_rollback",
    })
    .unwrap();
    context.lease.op_fence = u64::MAX;
    context.runtime_generation = u64::MAX;
    context.resource = OperationResource::Agent("agt-foreign".into());
    assert!(matches!(
        cold_allocation_dispatch(&context),
        Err(SandboxStoreError::InvalidTransaction(
            "invalid cold allocation dispatch"
        ))
    ));

    context.resource = OperationResource::Sandbox;
    assert!(matches!(
        journaled_cold_allocation_dispatch(&context),
        Err(SandboxStoreError::Corrupt(ref message)) if message == "origin_fence exceeds the BSON integer range"
    ));
    context.lease = original_lease;
    assert!(matches!(
        cold_allocation_dispatch_forms(&context),
        Err(SandboxStoreError::Corrupt(ref message)) if message == "runtime_generation exceeds the BSON integer range"
    ));
}

#[tokio::test]
async fn journal_binds_the_admitted_cold_allocation() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let store = CoreStore::new(client.database("cold_create_fixture"));
    let mut context = context();
    let (allocation, _) = store.create_allocation_journal(&context).unwrap();
    assert_eq!(allocation.sandbox_id, "sbx-journal");
    assert_eq!(allocation.allocation_id, "sbx-sbx-journal");
    assert_eq!(allocation.operation_id, "create-journal");
    assert_eq!(allocation.originating_fence, 6);
    assert_eq!(allocation.runtime_generation, 7);

    context.lease.op_fence = 5;
    let Err(error) = store.create_allocation_journal(&context) else {
        panic!("journal admitted a fence older than the original operation");
    };
    assert!(matches!(
        error,
        layer3_adapter::AdapterError::Rejected(ref message)
            if message == "Create provider dispatch has no matching durable authority"
    ));
}

#[test]
fn live_authority_retains_current_phase_and_original_dispatch() {
    let dispatch = dispatch();
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let live = provider_live_authority(phase, dispatch);
        assert_eq!(live.phase, phase);
        assert_eq!(live.status, "provisioning");
        assert!(live.require_live_lease);
        assert_eq!(live.marker_path, "$op_create_allocation_dispatch");
        assert_eq!(live.marker.dispatch.originating_fence, 6);
        assert_eq!(live.marker.dispatch.operation_id, "create-a");
        let version = live.marker.version.unwrap();
        assert_eq!((version.field, version.value), ("provider_post_version", 1));
    }
}

#[test]
fn receipt_authority_keeps_the_original_sandbox_and_operation() {
    let dispatch = dispatch();
    let authority = provider_receipt_authority(dispatch);
    assert_eq!(
        (authority.sandbox_path, authority.sandbox_id),
        ("_id", "sbx-original")
    );
    let [status, marker, operation] = authority.terms;
    assert!(matches!(
        status,
        ReceiptEquality::Status {
            path: "$status",
            value: "provisioning"
        }
    ));
    let ReceiptEquality::Marker { path, marker } = marker else {
        panic!("the marker equality must follow the status");
    };
    assert_eq!(path, "$op_create_allocation_dispatch");
    assert_eq!(marker.dispatch.operation_id, "create-a");
    assert_eq!(marker.dispatch.originating_fence, 6);
    assert_eq!(marker.version.unwrap().value, 1);
    assert!(matches!(
        operation,
        ReceiptEquality::Operation {
            path: "$op_lease.op_id",
            id: "create-a"
        }
    ));
}

fn dispatch() -> ColdDispatch<'static> {
    ColdDispatch {
        sandbox_id: "sbx-original",
        allocation_id: "sbx-sbx-original",
        operation_id: "create-a",
        originating_fence: 6,
        runtime_generation: 7,
        bson_origin_fence: 6,
        bson_runtime_generation: 7,
    }
}

#[test]
fn provider_post_read_preserves_the_runtime_guard() {
    let sandbox = provider_post_read(false, None);
    assert!(!sandbox.claim);
    assert_eq!(sandbox.post_root, "op_create_provider_posts");
    assert_eq!(sandbox.entry, "sandbox");
    assert_eq!(sandbox.projection, "op_create_provider_posts.sandbox");
    assert!(sandbox.runtime.is_none());
    assert_eq!(sandbox.include_field, 1);
    assert_eq!(sandbox.max_seconds, 2);

    let absent = provider_post_read(true, Some(None));
    assert!(absent.claim);
    assert_eq!(absent.entry, "claim");
    assert_eq!(absent.projection, "op_create_provider_posts.claim");
    let absent = absent.runtime.unwrap();
    assert_eq!(absent.path, "$record.runtime.runtime_id");
    assert_eq!(absent.expected, None);

    let exact = provider_post_read(true, Some(Some("runtime-a")))
        .runtime
        .unwrap();
    assert_eq!(exact.expected, Some("runtime-a"));
}

#[test]
fn provider_journal_slot_distinguishes_absent_and_malformed_evidence() {
    assert_eq!(provider_journal_slot::<u64>(JournalSlot::Missing), Ok(None));
    assert_eq!(
        provider_journal_slot::<u64>(JournalSlot::NonDocument),
        Err(())
    );
    assert_eq!(provider_journal_slot(JournalSlot::Document(7)), Ok(Some(7)));
}

#[test]
fn provider_journal_record_requires_original_allocation_and_resource() {
    let expected = post_allocation(7);
    let foreign = post_allocation(8);
    assert!(provider_journal_record_matches::<u8>(
        &expected, &expected, true, true, false, None
    ));
    assert!(!provider_journal_record_matches::<u8>(
        &expected, &foreign, true, true, false, None
    ));
    assert!(!provider_journal_record_matches::<u8>(
        &expected, &expected, true, false, false, None
    ));
    assert!(!provider_journal_record_matches(
        &expected,
        &expected,
        true,
        true,
        true,
        Some(&5)
    ));
    assert!(provider_journal_record_matches::<u8>(
        &expected, &expected, true, true, true, None
    ));
}

#[test]
fn provider_post_replay_requires_the_whole_request() {
    let original = post("digest-a");
    assert!(provider_post_identity_matches(&original, None));
    assert!(provider_post_identity_matches(
        &original,
        Some(post("digest-a"))
    ));
    assert!(!provider_post_identity_matches(
        &original,
        Some(post("digest-b"))
    ));
    assert!(!provider_post_identity_matches(
        &original,
        Some(ProviderPostIdentity {
            scope: "other-scope",
            ..post("digest-a")
        }),
    ));
}

fn post_allocation(runtime_generation: u64) -> AllocationIdentity<'static> {
    AllocationIdentity {
        sandbox_id: "sbx-a",
        allocation_id: "sbx-sbx-a",
        operation_id: "create-a",
        originating_fence: 6,
        runtime_generation,
    }
}

fn post(request_digest: &str) -> ProviderPostIdentity<'_> {
    ProviderPostIdentity {
        allocation: post_allocation(7),
        scope: "scope-a",
        namespace: "sandbox-pods",
        is_claim: true,
        name: "claim-a",
        request_digest,
    }
}

#[test]
fn provider_receipt_update_keeps_both_outcomes_exclusive() {
    let post = "immutable-post";
    let object = "object-a";
    let observed = provider_receipt_update(true, &post, Some(&object));
    assert_eq!(observed.post_path, "$op_create_provider_posts.claim.post");
    assert_eq!(observed.post, &post);
    assert_eq!(
        observed.other_outcome,
        "op_create_provider_posts.claim.refused"
    );
    assert_eq!(observed.target, "op_create_provider_posts.claim.object");
    assert_eq!(observed.observed, Some(&object));

    let refusal = provider_receipt_update::<_, &str>(false, &post, None);
    assert_eq!(refusal.post_path, "$op_create_provider_posts.sandbox.post");
    assert_eq!(
        refusal.other_outcome,
        "op_create_provider_posts.sandbox.object"
    );
    assert_eq!(refusal.target, "op_create_provider_posts.sandbox.refused");
    assert!(refusal.observed.is_none());
}

#[test]
fn provider_receipt_replay_uses_original_observation() {
    assert_eq!(
        provider_receipt_write(1, Some("uid-a")),
        ProviderReceiptWrite::Applied
    );
    for count in [0, 2, u64::MAX] {
        assert_eq!(
            provider_receipt_write(count, Some("uid-a")),
            ProviderReceiptWrite::ReadExisting {
                expected_uid: Some("uid-a")
            },
        );
    }
    assert!(!provider_receipt_matches(None, None));
    assert!(provider_receipt_matches(
        None,
        Some(ProviderReceiptObservation {
            refused: true,
            object: None,
        })
    ));
    assert!(!provider_receipt_matches(
        None,
        Some(ProviderReceiptObservation {
            refused: false,
            object: Some("uid-a"),
        })
    ));
    for (uid, expected) in [("uid-a", true), ("uid-b", false)] {
        assert_eq!(
            provider_receipt_matches(
                Some(uid),
                Some(ProviderReceiptObservation {
                    refused: false,
                    object: Some("uid-a"),
                })
            ),
            expected
        );
    }
}

#[test]
fn send_right_is_closed_during_rollback() {
    assert!(send_phase_is_open(OpExecPhase::Executing));
    assert!(!send_phase_is_open(OpExecPhase::FencingRollback));
}

#[test]
fn provider_send_keeps_the_original_post_and_lease_paths() {
    let claim = provider_send_update(true, &"original-claim", 1000);
    assert_eq!(claim.post, &"original-claim");
    assert_eq!(claim.slot, "op_create_provider_posts.claim");
    assert_eq!(claim.entry, "claim");

    let sandbox = provider_send_update(false, &"original-sandbox", 31);
    assert_eq!(sandbox.post, &"original-sandbox");
    assert_eq!(sandbox.slot, "op_create_provider_posts.sandbox");
    assert_eq!(sandbox.entry, "sandbox");

    for (plan, tick) in [(claim, 1000), (sandbox, 31)] {
        assert_eq!(plan.journal_field, "op_create_provider_posts");
        assert_eq!(plan.journal_path, "$op_create_provider_posts");
        assert_eq!(plan.missing_type, "missing");
        assert_eq!(plan.object_type, "object");
        assert_eq!(plan.server_time, "$$NOW");
        assert_eq!(plan.deadline_path, "$op_lease.deadline_at_ms");
        assert_eq!(plan.lease_expiry_path, "$op_lease.lease_until_ms");
        assert_eq!(plan.strict_before, "$lt");
        assert_eq!(plan.renewal_tick_ms, tick);
    }
}

#[test]
fn send_acknowledgement_preserves_exact_write_counts() {
    for (modified, matched, expected) in [
        (1, 1, SendAcknowledgement::Send),
        (1, 0, SendAcknowledgement::Send),
        (0, 1, SendAcknowledgement::RenewLease),
        (2, 1, SendAcknowledgement::RenewLease),
        (0, 0, SendAcknowledgement::ReadExistingPost),
        (2, 2, SendAcknowledgement::ReadExistingPost),
    ] {
        assert_eq!(send_acknowledgement(modified, matched), expected);
    }
}

#[test]
fn provider_replay_preserves_stored_outcomes() {
    assert_eq!(
        provider_post_replay::<u32>(None),
        ProviderPostReplay::Closed
    );
    assert_eq!(
        provider_post_replay(Some(ProviderSendObservation::<u32> {
            refused: true,
            object: None
        })),
        ProviderPostReplay::Refused,
    );
    for object in [None, Some(23)] {
        assert_eq!(
            provider_post_replay(Some(ProviderSendObservation {
                refused: false,
                object
            })),
            ProviderPostReplay::Observe { object },
        );
    }
}

#[test]
fn fenced_post_requires_rollback_phase() {
    assert!(!fenced_post_phase_is_open(OpExecPhase::Executing));
    assert!(fenced_post_phase_is_open(OpExecPhase::FencingRollback));
}

#[test]
fn fenced_post_requires_the_current_rollback_custody() {
    let current = FencedPostCustody {
        allocation: post_allocation(7),
        owner_member: "member-b",
        owner_epoch: 4,
        write_fence: 9,
    };
    assert!(fenced_post_custody_matches(&current, &current));
    for requested in [
        FencedPostCustody {
            allocation: post_allocation(6),
            ..current
        },
        FencedPostCustody {
            allocation: post_allocation(7),
            owner_member: "member-a",
            ..current
        },
        FencedPostCustody {
            allocation: post_allocation(7),
            owner_epoch: 3,
            ..current
        },
        FencedPostCustody {
            allocation: post_allocation(7),
            write_fence: 8,
            ..current
        },
    ] {
        assert!(!fenced_post_custody_matches(&current, &requested));
    }
}

#[test]
fn fenced_post_keeps_the_original_runtime_for_the_exact_action() {
    let held = Some("runtime-original");
    assert_eq!(
        fenced_post_runtime("a", "a", &held),
        Some(&Some("runtime-original"))
    );
    assert_eq!(fenced_post_runtime::<&str>("a", "a", &None), Some(&None));
    assert_eq!(fenced_post_runtime("a", "b", &held), None);
}

#[test]
fn claim_cleanup_keeps_original_post_and_receipt() {
    let post = doc! {"name": "original-claim"};
    let object = doc! {"uid": "object-a", "resource_version": "7"};
    let previous = Some(doc! {"uid": "object-a", "resource_version": "8"});
    let replacement = doc! {"uid": "object-a", "resource_version": "9"};
    let update = claim_cleanup_update(&post, &object, &previous, &replacement);
    assert_eq!(update.post_path, "$op_create_provider_posts.claim.post");
    assert_eq!(update.post, &post);
    assert_eq!(update.object_path, "$op_create_provider_posts.claim.object");
    assert_eq!(update.object, &object);
    assert_eq!(
        update.cleanup_path,
        "$op_create_provider_posts.claim.claim_cleanup"
    );
    assert_eq!(update.previous, &previous);
    assert_eq!(
        update.replacement_field,
        "op_create_provider_posts.claim.claim_cleanup"
    );
    assert_eq!(update.replacement, &replacement);
    assert!(claim_cleanup_update(&post, &object, &None, &replacement)
        .previous
        .is_none());
    assert!(cleanup_claim_uid_matches("object-a", Some("object-a")));
    assert!(!cleanup_claim_uid_matches("object-a", None));
    assert!(!cleanup_claim_uid_matches("object-a", Some("object-b")));
}

#[test]
fn checkpoint_readback_requires_the_original_post_object_and_refusal() {
    use cma_core_store::create_rollback::create_allocation_dispatch::rules::{
        retained_checkpoint_cleanup, CheckpointPost,
    };

    let record = |scope, object, refused| CheckpointPost {
        post: ProviderPostIdentity {
            scope,
            ..post("digest-a")
        },
        object,
        refused,
    };
    let object = Some(("uid-a", "5"));
    let expected = record("scope-a", object, false);
    let prior = Some(73u8);
    assert_eq!(
        retained_checkpoint_cleanup(&expected, Some((record("scope-a", object, false), &prior))),
        Some(&prior),
    );
    assert_eq!(retained_checkpoint_cleanup::<u8>(&expected, None), None);
    for different in [
        record("scope-a", Some(("uid-b", "5")), false),
        record("scope-a", Some(("uid-a", "6")), false),
        record("scope-a", None, false),
        record("scope-a", object, true),
        record("scope-b", object, false),
    ] {
        assert_eq!(
            retained_checkpoint_cleanup(&expected, Some((different, &prior))),
            None
        );
    }
    let absent_cleanup = None::<u8>;
    assert_eq!(
        retained_checkpoint_cleanup(
            &record("scope-a", None, false),
            Some((record("scope-a", None, false), &absent_cleanup)),
        ),
        Some(&absent_cleanup),
    );
}

#[test]
fn a_checkpoint_reports_a_changed_record_before_a_foreign_claim() {
    use cma_core_store::create_rollback::create_allocation_dispatch::rules::{
        checkpoint_write, CheckpointPost, CheckpointWrite,
    };

    let record = |version| CheckpointPost {
        post: post("digest-a"),
        object: Some(("claim-a", version)),
        refused: false,
    };
    let write = |observed: Option<(&'static str, &Option<u8>)>, object, claim| {
        checkpoint_write(
            &record("5"),
            observed.map(|(version, found)| (record(version), found)),
            &Some(73),
            |found, prior| found == prior,
            object,
            claim,
        )
    };
    let object = Some((7, "claim-a"));
    assert!(matches!(
        write(Some(("5", &Some(73))), object, Some("claim-a")),
        CheckpointWrite::Write(7)
    ));
    for (object, claim) in [
        (object, Some("claim-b")),
        (object, None),
        (None, Some("claim-a")),
    ] {
        assert!(matches!(
            write(Some(("5", &Some(73))), object, claim),
            CheckpointWrite::Invalid
        ));
        // Another earlier cleanup, another record or no record is reported first.
        for changed in [
            Some(("5", &Some(74))),
            Some(("5", &None)),
            Some(("6", &Some(73))),
            None,
        ] {
            assert!(matches!(
                write(changed, object, claim),
                CheckpointWrite::Superseded
            ));
        }
    }
}

#[tokio::test]
async fn a_cleanup_is_validated_before_its_post_is_read() {
    use layer3_adapter::{
        agent_sandbox::{NativePoolClaim, NativePoolMember},
        create_allocation::{CreateAllocationRollback, RecordedAllocationPost},
        AdapterError,
    };

    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let store = CoreStore::new(client.database("cold_create_fixture"));
    let context = context();
    let (allocation, journal) = store.create_allocation_journal(&context).unwrap();
    let post = RecordedAllocationPost {
        post: deserialize_from_document(doc! {
            "allocation": mongodb::bson::serialize_to_document(&allocation).unwrap(),
            "scope": "a".repeat(64), "namespace": "fixture", "resource": "claim", "name": "claim-a",
            "request_digest": "digest-original",
        })
        .unwrap(),
        object: None,
        claim_cleanup: None,
        refused: false,
    };
    // Another member owns this rollback, so the recorded POST is no longer its own.
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: "member-b".into(),
        owner_epoch: 9,
        write_fence: 8,
        action_key: context.quiescence_key().as_str().into(),
        original_runtime: None,
        native_claim: None,
    };
    let cleanup = super::create_terminal_custody::cleanup_fixture();
    assert!(!journal
        .checkpoint_claim_cleanup(&rollback, &post, &cleanup)
        .await
        .unwrap());

    let mut invalid = cleanup;
    invalid.members = vec![NativePoolMember::new("member".into(), "uid".into(), None)];
    assert!(matches!(
        journal.checkpoint_claim_cleanup(&rollback, &post, &invalid).await,
        Err(AdapterError::Rejected(message)) if message == "native cleanup authority is invalid"
    ));

    let member = || NativePoolMember::new("member".into(), "uid".into(), None);
    let mut repeated = super::create_terminal_custody::cleanup_fixture();
    repeated.claim = Some(NativePoolClaim {
        request: repeated.request.clone(),
        name: "claim-a".into(),
        uid: "claim-uid".into(),
        resource_version: "3".into(),
        sandbox_name: None,
    });
    repeated.members = vec![member(), member()];
    assert!(matches!(
        journal.checkpoint_claim_cleanup(&rollback, &post, &repeated).await,
        Err(AdapterError::Rejected(message)) if message == "native cleanup repeats a member name"
    ));
    // Another request in the claim is reported before the repeated name.
    repeated.claim.as_mut().unwrap().request.runtime_generation += 1;
    assert!(matches!(
        journal.checkpoint_claim_cleanup(&rollback, &post, &repeated).await,
        Err(AdapterError::Rejected(message)) if message == "native cleanup authority is invalid"
    ));
}

#[tokio::test]
async fn the_journal_port_forwards_each_post_unchanged() {
    use super::mongo_peer::{batch, Peer};
    use layer3_adapter::create_allocation::{
        AllocationObject, AllocationPost, AllocationResource, AllocationSend,
        CreateAllocationRollback, RecordedAllocationPost,
    };
    use mongodb::bson::serialize_to_document;

    let applied = || doc! {"ok": 1, "n": 1, "nModified": 1};
    let peer = Peer::start([applied(), applied(), applied()]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut executing = context();
    executing.lease.phase = OpExecPhase::Executing;
    let (allocation, journal) = store.create_allocation_journal(&executing).unwrap();
    let post = |resource: &str| -> AllocationPost {
        deserialize_from_document(doc! {
            "allocation": serialize_to_document(&allocation).unwrap(),
            "scope": "a".repeat(64), "namespace": "fixture", "resource": resource,
            "name": format!("{resource}-a"), "request_digest": "digest-original",
        })
        .unwrap()
    };
    let object = AllocationObject {
        uid: "claim-uid".into(),
        resource_version: "3".into(),
    };
    let (claim, sandbox) = (post("claim"), post("sandbox"));
    assert_eq!(
        journal.begin_post(&claim).await.unwrap(),
        AllocationSend::Send
    );
    journal.observe_post(&claim, &object).await.unwrap();
    journal.refuse_post(&sandbox).await.unwrap();
    let updates = peer.commands();
    assert_eq!(updates.len(), 3);
    let update = |at: usize| {
        updates[at].get_array("updates").unwrap()[0]
            .as_document()
            .unwrap()
            .clone()
    };
    let change = |at: usize| update(at).get("u").unwrap().clone();
    // The send needs the empty slot of its own resource and stores the whole POST there.
    let sent = update(0);
    assert_eq!(
        sent.get_document("q")
            .unwrap()
            .get_document("op_create_provider_posts.claim")
            .unwrap(),
        &doc! {"$exists": false}
    );
    let stage = sent.get_array("u").unwrap()[0].as_document().unwrap();
    let journal_field = stage
        .get_document("$set")
        .unwrap()
        .get_document("op_create_provider_posts")
        .unwrap();
    let merged = journal_field.get_array("$cond").unwrap()[1]
        .as_document()
        .unwrap();
    assert_eq!(
        merged.get_array("$mergeObjects").unwrap()[1]
            .as_document()
            .unwrap(),
        &doc! {"$literal": {"claim": {"post": serialize_to_document(&claim).unwrap()}}}
    );
    assert_eq!(
        change(1),
        doc! {"$set": {"op_create_provider_posts.claim.object": serialize_to_document(&object).unwrap()}}.into()
    );
    assert_eq!(
        change(2),
        doc! {"$set": {"op_create_provider_posts.sandbox.refused": true}}.into()
    );

    // A send that was recorded before is only observed, and only for the same request.
    let recorded = |stored: &AllocationPost| {
        let row = doc! {"_id": "sbx-journal", "op_create_provider_posts": {"claim": {
            "post": serialize_to_document(stored).unwrap(),
            "object": serialize_to_document(&object).unwrap(),
        }}};
        batch("sandboxes", [row])
    };
    let unchanged = || doc! {"ok": 1, "n": 0, "nModified": 0};
    peer.plan([unchanged(), recorded(&claim)]);
    assert_eq!(
        journal.begin_post(&claim).await.unwrap(),
        AllocationSend::Observe(Some(object.clone()))
    );
    for change in [
        |post: &mut AllocationPost| post.request_digest = "digest-other".into(),
        |post: &mut AllocationPost| post.name = "claim-b".into(),
        |post: &mut AllocationPost| post.namespace = "other".into(),
        |post: &mut AllocationPost| post.resource = AllocationResource::Sandbox,
    ] {
        let mut other = claim.clone();
        change(&mut other);
        peer.plan([unchanged(), recorded(&other)]);
        assert!(journal.begin_post(&claim).await.is_err());
    }
    assert_eq!(peer.commands().len(), 10);

    // A closed phase sends nothing. The rollback reads the original POST of its own custody.
    let context = context();
    let (allocation, journal) = store.create_allocation_journal(&context).unwrap();
    assert_eq!(
        journal.begin_post(&claim).await.unwrap(),
        AllocationSend::Closed
    );
    let mut rollback = CreateAllocationRollback {
        allocation,
        owner_member: "member-a".into(),
        owner_epoch: 9,
        write_fence: 8,
        action_key: context.quiescence_key().as_str().into(),
        original_runtime: None,
        native_claim: None,
    };
    assert!(peer.commands().is_empty());
    peer.plan([recorded(&claim)]);
    assert_eq!(
        journal
            .fenced_post(&rollback, AllocationResource::Claim)
            .await
            .unwrap(),
        Some(RecordedAllocationPost {
            post: claim.clone(),
            object: Some(object.clone()),
            claim_cleanup: None,
            refused: false,
        })
    );
    let commands = peer.commands();
    assert_eq!(
        commands[0].get_document("projection").unwrap(),
        &doc! {"op_create_provider_posts.claim": 1}
    );
    rollback.write_fence = 7;
    assert_eq!(
        journal
            .fenced_post(&rollback, AllocationResource::Claim)
            .await
            .unwrap(),
        None
    );
    assert!(peer.commands().is_empty());
}
