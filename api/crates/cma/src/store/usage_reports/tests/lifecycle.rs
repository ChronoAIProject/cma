use super::{allocated::request, *};
use layer2_core::sandbox::{
    runtime_update_parked, RuntimeBinding, Sandbox, SandboxHome, SandboxNativePool,
    SandboxReviveCause, SandboxRotationIdentity, SandboxStatus, SandboxWorkStep, TypedFailure,
};
use layer3_adapter::{
    agent_sandbox::*, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope,
    RuntimeImage, RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};
use serde_json::{json, Value};

const BASE: &str = "/api/v1/admin/usage/metrics/reports";
const INITIAL: &str = "/api/v1/admin/usage/metrics/initial/reports";
const HOLDER: &str = "lifecycle-usage-test";

fn ts(seconds: u64) -> String {
    layer2_core::rfc3339_at(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
}

fn native_home(id: &SandboxId) -> SandboxHome {
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "standard-rwo".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(id, policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority("native-vct-empty-v1", &["test", "default", "runtime"])
            .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                image: RuntimeImage {
                    uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.into(),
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

fn active_sandbox(id: &str, owner: &str, name: &str, at: u64) -> Sandbox {
    let mut sb = crate::store::sandbox_mongo_integration_tests::sandbox(id);
    sb.owner = SubjectId(owner.into());
    sb.name = name.into();
    sb.created_at = ts(at);
    sb.updated_at = ts(at);
    sb.last_activity_at = ts(at);
    sb.runtime = Some(RuntimeBinding {
        runtime_id: "agent-sandbox:member:sandbox-uid".into(),
        runtime_version: "image-v1".into(),
        bound_at: ts(at),
        boot_id: Some("b".repeat(32)),
        provision_generation: Some(1),
    });
    sb.lifecycle.runtime_generation_high_water = 1;
    sb.lifecycle.home = Some(Box::new(native_home(&sb.id)));
    sb.validate().unwrap();
    sb
}

fn rotating_sandbox(id: &str, owner: &str, name: &str, at: u64, parked: bool) -> Sandbox {
    let mut sb = active_sandbox(id, owner, name, at);
    sb.request_runtime_update("image-v2".into(), false, ts(at))
        .unwrap();
    let identity = SandboxRotationIdentity::capture(&sb, &[]).unwrap();
    sb.begin_image_rotation("image-v2".into(), identity, ts(at))
        .unwrap();
    if parked {
        let fence = sb.work.claim(HOLDER.into(), &ts(at), ts(at + 60)).unwrap();
        sb.park_failed_runtime_update(
            TypedFailure {
                class: "terminal_validation".into(),
                detail: "synthetic parked rotation".into(),
            },
            HOLDER,
            fence,
            ts(at),
        )
        .unwrap();
    }
    sb.validate().unwrap();
    assert_eq!(runtime_update_parked(&sb), parked);
    sb
}

fn step_lifecycle(
    sb: &mut Sandbox,
    at: u64,
    f: impl FnOnce(
        &mut Sandbox,
        u64,
    ) -> std::result::Result<(), layer2_core::sandbox::SandboxModelError>,
) {
    let fence = sb.work.claim(HOLDER.into(), &ts(at), ts(at + 60)).unwrap();
    f(sb, fence).unwrap();
}

fn parked_revive_sandbox(id: &str, owner: &str, name: &str, at: u64) -> Sandbox {
    let mut sb = active_sandbox(id, owner, name, at);
    sb.begin_pause(ts(at), Some("Paused for test.".into()))
        .unwrap();
    step_lifecycle(&mut sb, at, |v, f| {
        v.complete_lifecycle_persistent_pause(HOLDER, f, ts(at))
    });
    step_lifecycle(&mut sb, at, |v, f| {
        v.complete_lifecycle_agent_pause(HOLDER, f, ts(at))
    });
    step_lifecycle(&mut sb, at, |v, f| {
        v.complete_lifecycle_runtime_suspension(HOLDER, f, ts(at))
    });
    step_lifecycle(&mut sb, at, |v, f| {
        v.publish_lifecycle_paused(HOLDER, f, ts(at))
    });
    sb.begin_revive_with_managed_runtime(
        SandboxReviveCause::ExplicitRequest,
        Some("image-v2"),
        ts(at),
    )
    .unwrap();
    step_lifecycle(&mut sb, at, |v, f| {
        v.park_failed_runtime_update(
            TypedFailure {
                class: "terminal_validation".into(),
                detail: "synthetic parked revive".into(),
            },
            HOLDER,
            f,
            ts(at),
        )
    });
    sb.validate().unwrap();
    assert!(runtime_update_parked(&sb));
    sb
}

fn failed_sandbox(id: &str, owner: &str, name: &str, at: u64) -> Sandbox {
    let mut sb = active_sandbox(id, owner, name, at);
    sb.status = SandboxStatus::Failed;
    sb.failure = Some(TypedFailure {
        class: "runtime_error".into(),
        detail: "synthetic failure".into(),
    });
    sb.work.schedule(SandboxWorkStep::None, ts(at));
    sb.validate().unwrap();
    sb
}

fn usage_state(id: usize, owner: &str, name: &str, status: &str, at: u64) -> SandboxUsage {
    let mut s = state(id, at);
    s.owner = SubjectId(owner.into());
    s.name = name.into();
    s.status = status.into();
    s.allocation.running = status == "active";
    s
}

async fn insert_sandboxes(store: &ReportingStore, sandboxes: &[Sandbox]) {
    let docs: Vec<_> = sandboxes
        .iter()
        .map(|sb| crate::store::sandboxes::sandbox_document(sb, 1).unwrap())
        .collect();
    store
        .collection("sandboxes")
        .insert_many(docs)
        .await
        .unwrap();
}

async fn build_report(
    store: &Arc<ReportingStore>,
    from: u64,
    to: u64,
    statuses: &[&str],
) -> Report {
    let mut filters = json!({});
    if !statuses.is_empty() {
        filters["statuses"] = json!(statuses);
    }
    let (code, body) = request(
        store,
        "POST",
        BASE,
        "operator",
        true,
        json!({"from": from, "to": to, "filters": filters}),
    )
    .await;
    assert_eq!(code, 202, "{body}");
    let report_id = body["report_id"].as_str().unwrap();
    let lease = store
        .claim_report("report:0", "lifecycle-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lease.report.report_id, report_id);
    let generated =
        crate::sandbox_metrics::generate_fixture_with_collection(store.clone(), &lease, false)
            .await
            .unwrap();
    store
        .finish_report(&lease, generated.clone(), true)
        .await
        .unwrap();
    store
        .report(&scope("operator", true), report_id, now())
        .await
        .unwrap()
}

fn item_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["sandbox_id"].as_str().unwrap().to_owned())
        .collect()
}

fn find_item<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["sandbox_id"] == id)
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn parked_runtime_updates_classify_sort_persist_without_lifecycle_and_hydrate_live() {
    let store = fixture().await;
    let at = now();
    let from = at - 3600;
    let id = |n: usize| format!("sbx_{n:032x}");

    // id(1) is live Active while lagging sandbox_usage still says "rotating".
    let s1 = active_sandbox(&id(1), "owner-1", "Alpha Active", from);
    let s2 = rotating_sandbox(&id(2), "owner-1", "Beta Live Rotating", from, false);
    let s3 = rotating_sandbox(&id(3), "owner-1", "Gamma Parked Rotation", from, true);
    let s4 = parked_revive_sandbox(&id(4), "owner-1", "Delta Parked Revive", from);
    let s5 = failed_sandbox(&id(5), "owner-1", "Epsilon Failed", from);
    // id(6) is retired & purged from `sandboxes`.

    seed(
        &store,
        &[
            usage_state(1, "owner-1", "Alpha Active", "rotating", from),
            usage_state(2, "owner-1", "Beta Live Rotating", "rotating", from),
            usage_state(3, "owner-1", "Gamma Parked Rotation", "rotating", from),
            usage_state(4, "owner-1", "Delta Parked Revive", "reviving", from),
            usage_state(5, "owner-1", "Epsilon Failed", "failed", from),
            usage_state(6, "owner-1", "Zeta Retired", "retired", from),
        ],
    )
    .await;
    insert_sandboxes(&store, &[s1, s2, s3, s4, s5]).await;

    let failed = build_report(&store, from, at, &["failed"]).await;
    let (code, body) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes?sort=name&order=asc", failed.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(item_ids(&body), vec![id(4), id(5), id(3)]);

    let rotating = build_report(&store, from, at, &["rotating"]).await;
    let (_, body) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes", rotating.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(item_ids(&body), vec![id(2)]);

    let reviving = build_report(&store, from, at, &["reviving"]).await;
    let (_, body) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes", reviving.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert!(item_ids(&body).is_empty());

    let active = build_report(&store, from, at, &["active"]).await;
    let (_, body) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes", active.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(item_ids(&body), vec![id(1)]);

    let retired = build_report(&store, from, at, &["retired"]).await;
    let (_, body) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes", retired.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(item_ids(&body), vec![id(6)]);

    // Unfiltered report: verify Sort::Status groups parked rows under "failed",
    // persisted Mongo rows omit `lifecycle`, and page + initial + detail hydrate live.
    let all = build_report(&store, from, at, &[]).await;
    let stored_docs: Vec<Document> = store
        .collection(ROWS)
        .find(doc! {"report_id": &all.report_id})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(stored_docs.len(), 6);
    for doc in &stored_docs {
        let record = doc.get_document("record").unwrap();
        assert!(
            !record.contains_key("lifecycle"),
            "persisted record must never contain lifecycle: {record:?}"
        );
        let decoded: Row = decode(doc).unwrap();
        assert!(decoded.lifecycle.is_none());
    }

    let (code, sorted) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes?sort=status&order=asc", all.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    // "active" < "failed" (id 3, 4, 5) < "retired" (id 6) < "rotating" (id 2)
    assert_eq!(
        item_ids(&sorted),
        vec![id(1), id(3), id(4), id(5), id(6), id(2)]
    );

    let (code, initial_body) = request(
        &store,
        "POST",
        &format!("{INITIAL}/{}", all.report_id),
        "operator",
        true,
        json!({"first_page": {"limit": 50, "sort": "status", "order": "asc"}, "total_metrics": []}),
    )
    .await;
    assert_eq!(code, 200, "{initial_body}");
    let initial_rows = &initial_body["initial"]["rows"];

    for (sandbox_id, expected_status, expected_lifecycle) in [
        (
            id(1),
            "active",
            json!({"availability": "authoritative", "status": "active", "parked_runtime_update": false}),
        ),
        (
            id(2),
            "rotating",
            json!({"availability": "authoritative", "status": "rotating", "operation_purpose": "image_rotation", "parked_runtime_update": false}),
        ),
        (
            id(3),
            "rotating",
            json!({"availability": "authoritative", "status": "rotating", "operation_purpose": "image_rotation", "parked_runtime_update": true}),
        ),
        (
            id(4),
            "reviving",
            json!({"availability": "authoritative", "status": "reviving", "operation_purpose": "revive", "parked_runtime_update": true}),
        ),
        (
            id(6),
            "retired",
            json!({"availability": "authoritative", "status": "retired", "parked_runtime_update": false}),
        ),
    ] {
        for source in [&sorted, initial_rows] {
            let row = find_item(source, &sandbox_id);
            assert_eq!(row["status"], expected_status);
            assert_eq!(row["lifecycle"], expected_lifecycle);
        }
        let (code, detail) = request(
            &store,
            "GET",
            &format!("{BASE}/{}/sandboxes/{sandbox_id}", all.report_id),
            "operator",
            true,
            Value::Null,
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(detail["status"], expected_status);
        assert_eq!(detail["lifecycle"], expected_lifecycle);
    }

    store.db.drop().await.unwrap();
}

mod recovery_and_fallback;
