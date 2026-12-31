use super::{rules::retained_checkpoint_cleanup, *};
use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use layer2_core::{sandbox::lifecycle::OpExecPhase, SandboxId};

#[test]
fn checkpoint_projection_preserves_typed_record_equality() {
    let expected = RecordedAllocationPost {
        post: bson::deserialize_from_document(doc! {
            "allocation": {
                "sandbox_id": "sbx-journal", "allocation_id": "sbx-sbx-journal",
                "operation_id": "create-journal", "originating_fence": 6_i64, "runtime_generation": 7_i64,
            },
            "scope": "a".repeat(64), "namespace": "fixture", "resource": "claim", "name": "claim-a",
            "request_digest": "digest-original",
        })
        .unwrap(),
        object: Some(AllocationObject {
            uid: "claim-uid".into(),
            resource_version: "3".into(),
        }),
        claim_cleanup: None,
        refused: false,
    };
    let mut different_uid = expected.clone();
    different_uid.object.as_mut().unwrap().uid = "different-uid".into();
    let mut different_version = expected.clone();
    different_version.object.as_mut().unwrap().resource_version = "4".into();
    let mut different_digest = expected.clone();
    different_digest.post.request_digest = "different-post".into();
    for observed in [
        None,
        Some(expected.clone()),
        Some(different_uid),
        Some(different_version),
        Some(different_digest),
        Some(RecordedAllocationPost {
            object: None,
            ..expected.clone()
        }),
        Some(RecordedAllocationPost {
            refused: true,
            ..expected.clone()
        }),
    ] {
        let seen = observed
            .as_ref()
            .map(|record| (checkpoint_post(record), &record.claim_cleanup));
        let accepted = retained_checkpoint_cleanup(&checkpoint_post(&expected), seen)
            == Some(&expected.claim_cleanup);
        assert_eq!(accepted, observed.as_ref() == Some(&expected));
    }
}

#[tokio::test]
async fn live_and_returning_post_bson_diverge_after_takeover() {
    let mut journal = fixture_journal().await;

    let marker = doc! {
        "op_id": "create-journal", "origin_fence": 6_i64,
        "allocation_id": "sbx-sbx-journal", "runtime_generation": 7_i64,
        "provider_post_version": 1_i32,
    };
    let expected_receipt = doc! {
        "_id": "sbx-journal",
        "$and": [
            {"$expr": {"$eq": ["$status", "provisioning"]}},
            {"$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker.clone()}]}},
            {"$expr": {"$eq": ["$op_lease.op_id", {"$literal": "create-journal"}]}},
        ],
    };
    assert_eq!(journal.receipt_authority().unwrap(), expected_receipt);

    let original_live = journal.authority().unwrap();
    let original_terms = original_live.get_array("$and").unwrap();
    let original_phase = original_terms[0].as_document().unwrap();
    assert_eq!(original_phase.get_i64("op_lease.op_fence").unwrap(), 6);
    assert_eq!(
        original_phase.get_str("op_lease.phase").unwrap(),
        "executing"
    );

    journal.context.lease = bson::deserialize_from_document(doc! {
        "op_id": "create-journal",
        "op_kind": "provision_sandbox",
        "op_fence": 8_i64,
        "admitted_fence": 6_i64,
        "owner_member": "member-b",
        "lease_until_ms": 150_i64,
        "deadline_at_ms": 200_i64,
        "phase": "fencing_rollback",
    })
    .unwrap();
    journal.context.owner_epoch = 3;
    journal.context.attempt = 4;

    let successor_live = journal.authority().unwrap();
    let successor_terms = successor_live.get_array("$and").unwrap();
    assert_eq!(successor_terms.len(), 2);
    assert_eq!(
        successor_terms[1],
        bson::Bson::Document(doc! {
            "$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]}
        })
    );
    assert_eq!(original_terms[1], successor_terms[1]);
    let successor_phase = successor_terms[0].as_document().unwrap();
    assert_eq!(successor_phase.get_str("_id").unwrap(), "sbx-journal");
    assert_eq!(successor_phase.get_str("status").unwrap(), "provisioning");
    assert_eq!(successor_phase.get_i64("op_lease.op_fence").unwrap(), 8);
    assert_eq!(
        successor_phase.get_str("op_lease.owner_member").unwrap(),
        "member-b"
    );
    assert_eq!(
        successor_phase.get_str("op_lease.phase").unwrap(),
        "fencing_rollback"
    );
    assert_eq!(successor_phase.get_i64("owner_epoch").unwrap(), 3);
    assert_eq!(
        successor_phase.get_document("op_attempt").unwrap(),
        &doc! { "$eq": 4_i64 }
    );
    let guards = successor_phase
        .get_document("$expr")
        .unwrap()
        .get_array("$and")
        .unwrap();
    assert_eq!(
        guards.last(),
        Some(&bson::Bson::Document(doc! {
            "$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}],
        }))
    );
    assert_eq!(journal.receipt_authority().unwrap(), expected_receipt);
    journal.context.lease.op_id = "create-other".into();
    let other_receipt = journal.receipt_authority().unwrap();
    let terms = other_receipt.get_array("$and").unwrap();
    assert_eq!(
        terms[2],
        bson::Bson::Document(doc! {
            "$expr": {"$eq": ["$op_lease.op_id", {"$literal": "create-other"}]}
        })
    );
    assert_ne!(terms[1], expected_receipt.get_array("$and").unwrap()[1]);

    journal.context.resource = OperationResource::Agent("agt-foreign".into());
    for result in [journal.authority(), journal.receipt_authority()] {
        assert!(matches!(
            result,
            Err(AdapterError::Rejected(ref message))
                if message == "Create provider dispatch has no matching durable authority"
        ));
    }
}

#[test]
fn post_read_runtime_guard_preserves_absent_and_exact_shapes() {
    let mut authority = doc! { "$and": [ { "_id": "sbx-journal" } ] };
    render_runtime_filter(&mut authority, &provider_post_read(false, None));
    assert!(authority.get("$expr").is_none());

    render_runtime_filter(&mut authority, &provider_post_read(true, Some(None)));
    assert_eq!(
        authority.get_document("$expr").unwrap(),
        &doc! { "$eq": [ { "$ifNull": ["$record.runtime.runtime_id", null] }, {"$literal": null} ] }
    );

    render_runtime_filter(
        &mut authority,
        &provider_post_read(true, Some(Some("runtime-a"))),
    );
    assert_eq!(
        authority.get_document("$expr").unwrap(),
        &doc! { "$eq": [ { "$ifNull": ["$record.runtime.runtime_id", null] }, {"$literal": "runtime-a"} ] }
    );
    assert_eq!(authority.get_array("$and").unwrap().len(), 1);
}

#[test]
fn send_update_encodes_exact_slot_and_strict_server_time_guards() {
    for (resource, slot) in [
        ("claim", "op_create_provider_posts.claim"),
        ("sandbox", "op_create_provider_posts.sandbox"),
    ] {
        let post = doc! {
            "allocation": {
                "sandbox_id": "sbx-journal", "allocation_id": "sbx-sbx-journal",
                "operation_id": "create-journal", "originating_fence": 6_i64, "runtime_generation": 7_i64,
            },
            "scope": "a".repeat(64), "namespace": "fixture", "resource": resource,
            "name": "provider-object", "request_digest": "digest-original",
        };
        let submitted = bson::deserialize_from_document(post.clone()).unwrap();
        let preexisting = doc! {"$and": [{"_id": "sbx-journal"}, {"status": "provisioning"}]};
        let (filter, update) = render_send_update(preexisting, &submitted).unwrap();
        assert_eq!(
            filter,
            doc! {
                "$and": [{"_id": "sbx-journal"}, {"status": "provisioning"}],
                slot: {"$exists": false},
                "$expr": {"$and": [
                    {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                    {"$in": [{"$type": "$op_create_provider_posts"}, ["missing", "object"]]},
                ]},
            }
        );
        assert_eq!(
            update,
            vec![doc! {"$set": {"op_create_provider_posts": {"$cond": [
                {"$lt": [
                    {"$add": [{"$toLong": "$$NOW"}, 1000_i64]},
                    {"$min": ["$op_lease.lease_until_ms", "$op_lease.deadline_at_ms"]},
                ]},
                {"$mergeObjects": ["$op_create_provider_posts", {"$literal": { resource: {"post": post} }}]},
                "$op_create_provider_posts",
            ]}}}]
        );
    }
}

#[tokio::test]
async fn fenced_post_refuses_stale_custody_before_the_driver_read() {
    let mut journal = fixture_journal().await;
    let mut request = CreateAllocationRollback {
        allocation: create_identity(&journal.context).unwrap(),
        owner_member: "member-a".into(),
        owner_epoch: 2,
        write_fence: 6,
        action_key: journal.context.quiescence_key().as_str().into(),
        original_runtime: None,
        native_claim: None,
    };
    let original_resource = journal.context.resource.clone();
    journal.context.resource = OperationResource::Agent("not-a-sandbox".into());
    assert!(journal
        .fenced_post(&request, AllocationResource::Claim)
        .await
        .unwrap()
        .is_none());

    journal.context.lease.phase = OpExecPhase::FencingRollback;
    assert!(matches!(
        journal.fenced_post(&request, AllocationResource::Claim).await,
        Err(AdapterError::Rejected(ref message))
            if message == "Create provider dispatch has no matching durable authority"
    ));

    journal.context.resource = original_resource;
    journal.context.lease.owner_member = "member-b".into();
    assert!(journal
        .fenced_post(&request, AllocationResource::Claim)
        .await
        .unwrap()
        .is_none());

    request.owner_member = "member-b".into();
    request.action_key = "foreign-action".into();
    assert!(journal
        .fenced_post(&request, AllocationResource::Claim)
        .await
        .unwrap()
        .is_none());
}

#[test]
fn claim_cleanup_update_retains_the_three_literal_cas_operands() {
    let post = doc! {"request_digest": "original-post"};
    let object = doc! {"uid": "original-claim", "resource_version": "7"};
    let previous = doc! {"members": ["member-a"]};
    let replacement = doc! {"members": ["member-a", "member-b"]};
    for (prior, expected) in [
        (None, bson::Bson::Null),
        (Some(previous.clone()), bson::Bson::Document(previous)),
    ] {
        let (filter, update) = render_claim_cleanup_update(
            doc! {"_id": "sbx-journal"},
            &post,
            &object,
            &prior,
            &replacement,
        )
        .unwrap();
        assert_eq!(
            filter,
            doc! {
                "_id": "sbx-journal",
                "$expr": {"$and": [
                    {"$eq": ["$op_create_provider_posts.claim.post", {"$literal": post.clone()}]},
                    {"$eq": ["$op_create_provider_posts.claim.object", {"$literal": object.clone()}]},
                    {"$eq": [{"$ifNull": ["$op_create_provider_posts.claim.claim_cleanup", null]}, {"$literal": expected}]},
                ]},
            }
        );
        assert_eq!(
            update,
            doc! {"$set": {
                "op_create_provider_posts.claim.claim_cleanup": {"members": ["member-a", "member-b"]},
            }}
        );
    }
}

#[tokio::test]
async fn provider_post_checks_allocation_before_provider_scope() {
    let journal = fixture_journal().await;
    let mut post: AllocationPost = bson::deserialize_from_document(doc! {
        "allocation": {
            "sandbox_id": "sbx-journal", "allocation_id": "sbx-sbx-journal",
            "operation_id": "create-journal", "originating_fence": 6_i64, "runtime_generation": 8_i64,
        },
        "scope": "invalid", "namespace": "fixture", "resource": "claim", "name": "claim-a",
        "request_digest": "digest-original",
    }).unwrap();
    assert!(
        matches!(journal.validate_post(&post), Err(AdapterError::Rejected(message))
        if message == "Create provider dispatch has no matching durable authority")
    );

    post.allocation.runtime_generation = 7;
    for invalid in [
        "invalid".to_owned(),
        "a".repeat(63),
        "a".repeat(65),
        format!("{}F", "a".repeat(63)),
        format!("{}é", "a".repeat(62)),
    ] {
        post.scope = bson::deserialize_from_bson(bson::Bson::String(invalid)).unwrap();
        assert!(
            matches!(journal.validate_post(&post), Err(AdapterError::Rejected(message))
            if message == "home provider scope is invalid")
        );
    }

    let scope = "0123456789abcdef".repeat(4);
    post.scope = bson::deserialize_from_bson(bson::Bson::String(scope)).unwrap();
    assert!(journal.validate_post(&post).is_ok());
}

#[tokio::test]
async fn post_read_decodes_only_the_original_resource_and_evidence() {
    let journal = fixture_journal().await;
    let read = provider_post_read(true, None);
    assert!(journal.read_record(&read, None).unwrap().is_none());
    for row in [
        doc! {},
        doc! { "op_create_provider_posts": { "sandbox": {} } },
    ] {
        assert!(journal.read_record(&read, Some(&row)).unwrap().is_none());
    }
    for row in [
        doc! { "op_create_provider_posts": null },
        doc! { "op_create_provider_posts": { "claim": 1 } },
        doc! { "op_create_provider_posts": { "claim": { "refused": false } } },
    ] {
        assert_eq!(
            journal
                .read_record(&read, Some(&row))
                .err()
                .unwrap()
                .to_string(),
            invalid().to_string(),
        );
    }

    let post = doc! {
        "allocation": {
            "sandbox_id": "sbx-journal", "allocation_id": "sbx-sbx-journal",
            "operation_id": "create-journal", "originating_fence": 6_i64, "runtime_generation": 7_i64,
        },
        "scope": "a".repeat(64), "namespace": "fixture", "resource": "claim", "name": "claim-a",
        "request_digest": "digest-original",
    };
    let object = doc! { "uid": "claim-uid", "resource_version": "3" };
    let row = doc! {
        "op_create_provider_posts": { "claim": { "post": post.clone(), "object": object.clone() } },
    };
    let held = journal.read_record(&read, Some(&row)).unwrap().unwrap();
    assert_eq!(held.post.request_digest, "digest-original");
    assert_eq!(held.object.unwrap().uid, "claim-uid");

    let replay: AllocationPost = bson::deserialize_from_document(post.clone()).unwrap();
    let observed = journal.read_record(&read, Some(&row)).unwrap();
    assert!(match_recorded_post(&replay, observed).unwrap().is_some());
    let observed = journal.read_record(&read, Some(&row)).unwrap();
    let wrong = AllocationPost {
        request_digest: "foreign-post".into(),
        ..replay
    };
    assert_eq!(
        match_recorded_post(&wrong, observed)
            .err()
            .unwrap()
            .to_string(),
        invalid().to_string()
    );

    let conflicting = doc! {
        "op_create_provider_posts": { "claim": { "post": post.clone(), "object": object, "refused": true } },
    };
    assert_eq!(
        journal
            .read_record(&read, Some(&conflicting))
            .err()
            .unwrap()
            .to_string(),
        invalid().to_string()
    );
    let mut wrong_resource = post;
    wrong_resource.insert("resource", "sandbox");
    let row = doc! { "op_create_provider_posts": { "claim": { "post": wrong_resource } } };
    assert_eq!(
        journal
            .read_record(&read, Some(&row))
            .err()
            .unwrap()
            .to_string(),
        invalid().to_string()
    );
}

async fn fixture_journal() -> MongoAllocationDispatch {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    MongoAllocationDispatch {
        sandboxes: client
            .database("cold_create_fixture")
            .collection("sandboxes"),
        context: OperationContext {
            sandbox_id: SandboxId("sbx-journal".into()),
            resource: OperationResource::Sandbox,
            lease: bson::deserialize_from_document(doc! {
                "op_id": "create-journal",
                "op_kind": "provision_sandbox",
                "op_fence": 6_i64,
                "owner_member": "member-a",
                "lease_until_ms": 100_i64,
                "deadline_at_ms": 200_i64,
                "phase": "executing",
            })
            .unwrap(),
            owner_epoch: 2,
            runtime_generation: 7,
            attempt: 3,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "sbx-sbx-journal".into(),
                claim: None,
                controller: None,
            },
        },
    }
}

#[tokio::test]
async fn receipt_update_binds_the_original_post_and_excludes_both_outcomes() {
    let journal = fixture_journal().await;
    let post: AllocationPost = bson::deserialize_from_document(doc! {
        "allocation": {
            "sandbox_id": "sbx-journal", "allocation_id": "sbx-sbx-journal",
            "operation_id": "create-journal", "originating_fence": 6_i64, "runtime_generation": 7_i64,
        },
        "scope": "a".repeat(64), "namespace": "fixture", "resource": "claim", "name": "claim-a",
        "request_digest": "digest-original",
    }).unwrap();
    let object = AllocationObject {
        uid: "uid-a".into(),
        resource_version: "3".into(),
    };
    let (observed, change) = journal.receipt_update(&post, Some(&object)).unwrap();
    let expected = doc! { "$eq": [
        "$op_create_provider_posts.claim.post",
        { "$literal": bson::serialize_to_document(&post).unwrap() }
    ] };
    assert_eq!(observed.get_document("$expr").unwrap(), &expected);
    assert_eq!(
        observed
            .get_document("op_create_provider_posts.claim.refused")
            .unwrap(),
        &doc! {"$exists": false}
    );
    assert_eq!(
        observed
            .get_document("op_create_provider_posts.claim.object")
            .unwrap(),
        &doc! {"$exists": false}
    );
    assert_eq!(
        change,
        doc! { "$set": {
            "op_create_provider_posts.claim.object": { "uid": "uid-a", "resource_version": "3" }
        }}
    );
    let (refused, change) = journal.receipt_update(&post, None).unwrap();
    assert_eq!(refused.get_document("$expr").unwrap(), &expected);
    assert_eq!(
        refused
            .get_document("op_create_provider_posts.claim.object")
            .unwrap(),
        &doc! {"$exists": false}
    );
    assert_eq!(
        refused
            .get_document("op_create_provider_posts.claim.refused")
            .unwrap(),
        &doc! {"$exists": false}
    );
    assert_eq!(
        change,
        doc! { "$set": { "op_create_provider_posts.claim.refused": true } }
    );
}

#[test]
fn a_checkpoint_view_names_the_resource_and_keeps_every_field_of_its_post() {
    let post = |resource: &str| -> AllocationPost {
        bson::deserialize_from_document(doc! {
            "allocation": {
                "sandbox_id": "sbx-journal", "allocation_id": "sbx-sbx-journal",
                "operation_id": "create-journal", "originating_fence": 6_i64,
                "runtime_generation": 7_i64,
            },
            "scope": "a".repeat(64), "namespace": "fixture-namespace", "resource": resource,
            "name": "post-name", "request_digest": "digest-original",
        })
        .unwrap()
    };
    let object = AllocationObject {
        uid: "object-uid".into(),
        resource_version: "3".into(),
    };
    for (resource, is_claim) in [("claim", true), ("sandbox", false)] {
        for (object, refused) in [(Some(object.clone()), false), (None, true), (None, false)] {
            let record = RecordedAllocationPost {
                post: post(resource),
                object,
                claim_cleanup: None,
                refused,
            };
            let view = checkpoint_post(&record);
            assert_eq!(view.post.is_claim, is_claim, "{resource}");
            assert_eq!(view.post.scope, "a".repeat(64));
            assert_eq!(view.post.namespace, "fixture-namespace");
            assert_eq!(view.post.name, "post-name");
            assert_eq!(view.post.request_digest, "digest-original");
            let allocation = &view.post.allocation;
            assert_eq!(allocation.sandbox_id, "sbx-journal");
            assert_eq!(allocation.allocation_id, "sbx-sbx-journal");
            assert_eq!(allocation.operation_id, "create-journal");
            assert_eq!(allocation.originating_fence, 6);
            assert_eq!(allocation.runtime_generation, 7);
            let stored = record.object.is_some();
            assert_eq!(view.object, stored.then_some(("object-uid", "3")));
            assert_eq!(view.refused, refused);
        }
    }
}
