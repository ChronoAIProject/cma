use layer2_core::{sandbox::store::SandboxLimitClass, MAX_SANDBOX_LIMIT};

use super::*;

const PATH: &str = "/api/v1/admin/settings";
const ADMIN: [Capability; 1] = [Capability::ConfigurePlatform];

#[tokio::test]
async fn settings_reject_sandbox_quotas_above_u16_max_on_put_and_patch() {
    let fixture = fixture(false);
    let initial = response_json(send(&fixture.app, Method::GET, PATH, None, ADMIN).await).await;
    let baseline_settings = initial["settings"].clone();
    let over = MAX_SANDBOX_LIMIT + 1;

    for (field, bad_value) in [
        ("max_sandboxes_per_user", over),
        ("max_sandboxes_per_user", u32::MAX),
        ("visitor_max_sandboxes", over),
        ("visitor_max_sandboxes", u32::MAX),
    ] {
        let mut limits = baseline_settings["limits"].clone();
        limits[field] = bad_value.into();
        let patch_response = send(
            &fixture.app,
            Method::PATCH,
            PATH,
            Some(json!({"expected_revision": 0, "limits": limits})),
            ADMIN,
        )
        .await;
        assert_eq!(
            patch_response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "PATCH {field}={bad_value}"
        );
        assert_eq!(
            response_json(patch_response).await["code"],
            "invalid_request"
        );

        let mut replacement = baseline_settings.clone();
        replacement["limits"][field] = bad_value.into();
        let put_response = send(
            &fixture.app,
            Method::PUT,
            PATH,
            Some(json!({"expected_revision": 0, "settings": replacement})),
            ADMIN,
        )
        .await;
        assert_eq!(
            put_response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "PUT {field}={bad_value}"
        );
        assert_eq!(response_json(put_response).await["code"], "invalid_request");
    }

    let current = response_json(send(&fixture.app, Method::GET, PATH, None, ADMIN).await).await;
    assert_eq!(current["revision"], 0);
    assert_eq!(current["settings"], baseline_settings);
    let configures = fixture
        .activity
        .records
        .lock()
        .unwrap()
        .iter()
        .filter(|record| record.action == ActivityAction::Configure)
        .count();
    assert_eq!(configures, 0);
}

#[tokio::test]
async fn settings_accept_u16_sandbox_quota_boundaries_and_u32_launch_limits() {
    let fixture = fixture(false);
    let initial = response_json(send(&fixture.app, Method::GET, PATH, None, ADMIN).await).await;

    let patched = send(
        &fixture.app,
        Method::PATCH,
        PATH,
        Some(json!({
            "expected_revision": 0,
            "limits": {
                "max_sandboxes_per_user": MAX_SANDBOX_LIMIT,
                "visitor_max_sandboxes": MAX_SANDBOX_LIMIT,
                "visitor_max_launches_per_day": MAX_SANDBOX_LIMIT + 1
            }
        })),
        ADMIN,
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    let patched = response_json(patched).await;
    assert_eq!(patched["revision"], 1);
    assert_eq!(
        patched["settings"]["limits"]["max_sandboxes_per_user"],
        MAX_SANDBOX_LIMIT
    );
    assert_eq!(
        patched["settings"]["limits"]["visitor_max_sandboxes"],
        MAX_SANDBOX_LIMIT
    );
    assert_eq!(
        patched["settings"]["limits"]["visitor_max_launches_per_day"],
        MAX_SANDBOX_LIMIT + 1
    );

    let stored = fixture.settings.current().await.unwrap();
    assert_eq!(
        SandboxLimitClass::Owner
            .current_limit(&stored.settings)
            .unwrap(),
        u16::MAX
    );
    assert_eq!(
        SandboxLimitClass::Visitor
            .current_limit(&stored.settings)
            .unwrap(),
        u16::MAX
    );

    let mut replacement = initial["settings"].clone();
    replacement["limits"]["max_sandboxes_per_user"] = 0.into();
    replacement["limits"]["visitor_max_sandboxes"] = 0.into();
    replacement["limits"]["visitor_max_launches_per_day"] = u32::MAX.into();
    let replaced = send(
        &fixture.app,
        Method::PUT,
        PATH,
        Some(json!({"expected_revision": 1, "settings": replacement})),
        ADMIN,
    )
    .await;
    assert_eq!(replaced.status(), StatusCode::OK);
    let replaced = response_json(replaced).await;
    assert_eq!(replaced["revision"], 2);
    assert_eq!(replaced["settings"]["limits"]["max_sandboxes_per_user"], 0);
    assert_eq!(replaced["settings"]["limits"]["visitor_max_sandboxes"], 0);
    assert_eq!(
        replaced["settings"]["limits"]["visitor_max_launches_per_day"],
        u32::MAX
    );

    let stored = fixture.settings.current().await.unwrap();
    assert_eq!(
        SandboxLimitClass::Owner
            .current_limit(&stored.settings)
            .unwrap(),
        0
    );
    assert_eq!(
        SandboxLimitClass::Visitor
            .current_limit(&stored.settings)
            .unwrap(),
        0
    );
}

#[test]
fn settings_openapi_documents_u16_bounds_for_sandbox_quotas() {
    let document = serde_json::to_value(crate::rest::openapi::document()).unwrap();
    let properties = &document["components"]["schemas"]["PlatformLimitsBody"]["properties"];
    for field in ["max_sandboxes_per_user", "visitor_max_sandboxes"] {
        assert_eq!(properties[field]["minimum"], 0, "{field}");
        assert_eq!(properties[field]["maximum"], MAX_SANDBOX_LIMIT, "{field}");
    }
    assert!(
        properties["visitor_max_launches_per_day"]
            .get("maximum")
            .is_none(),
        "daily launches remain u32"
    );
}

#[tokio::test]
async fn operator_changes_ordinary_relay_concurrency_without_losing_legacy_puts() {
    let fixture = fixture(false);
    let initial = response_json(send(&fixture.app, Method::GET, PATH, None, ADMIN).await).await;
    assert_eq!(
        initial["concurrency_defaults"]["ordinary_relay_requests"], 256,
        "report the AM startup limit"
    );
    assert_eq!(
        initial["settings"]["concurrency"]["ordinary_relay_requests"],
        Value::Null
    );
    assert_eq!(
        initial["concurrency_defaults"]["file_preview_concurrency"],
        8
    );
    let mut old_client = initial["settings"].clone();
    old_client.as_object_mut().unwrap().remove("concurrency");

    let mut settings = initial["settings"].clone();
    settings["concurrency"]["ordinary_relay_requests"] = 4096.into();
    settings["concurrency"]["file_preview_concurrency"] = 3.into();
    let put = json!({"expected_revision":0,"settings":settings});
    assert_eq!(
        send(&fixture.app, Method::PUT, PATH, Some(put.clone()), [])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let saved = send(&fixture.app, Method::PUT, PATH, Some(put), ADMIN).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let saved = response_json(saved).await;
    assert_eq!(
        saved["settings"]["concurrency"]["ordinary_relay_requests"],
        4096
    );
    let legacy_put = json!({"expected_revision":1,"settings":old_client});
    let preserved = send(
        &fixture.app,
        Method::PUT,
        PATH,
        Some(legacy_put.clone()),
        ADMIN,
    )
    .await;
    assert_eq!(preserved.status(), StatusCode::OK);
    assert_eq!(
        response_json(preserved).await["settings"]["concurrency"]["ordinary_relay_requests"],
        4096
    );
    assert_eq!(
        send(&fixture.app, Method::PUT, PATH, Some(legacy_put), ADMIN)
            .await
            .status(),
        StatusCode::CONFLICT
    );

    for invalid in [json!(0), json!(4097), json!(-1), json!(1.5), json!("1")] {
        for method in [Method::PATCH, Method::PUT] {
            let mut replacement = saved["settings"].clone();
            replacement["concurrency"]["ordinary_relay_requests"] = invalid.clone();
            let body = if method == Method::PUT {
                json!({"expected_revision":2, "settings":replacement})
            } else {
                json!({"expected_revision":2, "concurrency":replacement["concurrency"]})
            };
            assert_eq!(
                send(&fixture.app, method, PATH, Some(body), ADMIN)
                    .await
                    .status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{invalid}"
            );
        }
    }

    for invalid in [json!(0), json!(9)] {
        let mut replacement = saved["settings"].clone();
        replacement["concurrency"]["file_preview_concurrency"] = invalid;
        let body = json!({"expected_revision":2,"settings":replacement});
        assert_eq!(
            send(&fixture.app, Method::PUT, PATH, Some(body), ADMIN)
                .await
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    for (revision, limit) in [(2, json!(1)), (3, Value::Null)] {
        let body = json!({"expected_revision":revision, "concurrency":{"ordinary_relay_requests":limit,"file_preview_concurrency":null}});
        let result = send(&fixture.app, Method::PATCH, PATH, Some(body), ADMIN).await;
        assert_eq!(result.status(), StatusCode::OK);
        assert_eq!(
            response_json(result).await["settings"]["concurrency"]["ordinary_relay_requests"],
            limit
        );
    }
}

#[tokio::test]
async fn runtime_capacity_is_projected_only_when_available_and_never_writable() {
    let app = fixture(false).app;
    let old = response_json(send(&app, Method::GET, PATH, None, ADMIN).await).await;
    assert!(old.get("runtime_capacity").is_none());
    assert!(old["concurrency_defaults"]
        .get("agent_open_concurrency")
        .is_none());
    let service = PlatformSettingsService::new(
        Arc::new(MemorySettings::default()),
        ActivityService::new(Arc::new(MemoryActivity::default())),
    )
    .with_runtime_limits(layer2_core::platform_service::RuntimeLimits {
        streams: 150,
        stream_reserve: 12,
        requests: 50,
        request_reserve: 1,
        unpooled_request_reserve: 8,
        connections: 16,
        connection_reserve: 4,
    });
    let app = super::platform_settings_router(Arc::new(service));
    let initial = response_json(send(&app, Method::GET, PATH, None, ADMIN).await).await;
    assert_eq!(
        initial["runtime_capacity"],
        json!({
            "streams": {"ordinary":138, "reserved":12},
            "requests": {"ordinary":49, "reserved":1},
            "unpooled_requests": {"ordinary":42, "reserved":8},
            "connections": {"ordinary":12, "reserved":4}
        })
    );
    assert!(initial["settings"].get("runtime_capacity").is_none());
    assert_eq!(initial["concurrency_defaults"]["agent_open_concurrency"], 4);
    let body = json!({"expected_revision":0, "runtime_capacity":initial["runtime_capacity"]});
    let result = send(&app, Method::PATCH, PATH, Some(body), ADMIN).await;
    assert_eq!(result.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let current = response_json(send(&app, Method::GET, PATH, None, ADMIN).await).await;
    assert_eq!(initial, current);
}

#[tokio::test]
async fn concurrency_edits_merge_one_store_snapshot_and_keep_sibling_limits() {
    let store = Arc::new(MemorySettings::default());
    let service = Arc::new(PlatformSettingsService::new(
        store.clone(),
        ActivityService::new(Arc::new(MemoryActivity::default())),
    ));
    let app = super::platform_settings_router(service);
    let patch = json!({"expected_revision": 0, "concurrency": {
        "ordinary_relay_requests": 5, "file_preview_concurrency": 3
    }});
    let saved = send(&app, Method::PATCH, PATH, Some(patch), ADMIN).await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(
        store.reads.load(std::sync::atomic::Ordering::Relaxed),
        1,
        "PATCH must merge and validate a single revisioned read"
    );
    let mut legacy = response_json(saved).await["settings"].clone();
    legacy.as_object_mut().unwrap().remove("concurrency");
    let replace = json!({"expected_revision":1,"settings":legacy});
    let saved = send(&app, Method::PUT, PATH, Some(replace.clone()), ADMIN).await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(store.reads.load(std::sync::atomic::Ordering::Relaxed), 2);
    assert_eq!(
        response_json(saved).await["settings"]["concurrency"],
        json!({"ordinary_relay_requests":5, "file_preview_concurrency":3, "agent_open_concurrency":null})
    );
    assert_eq!(
        send(&app, Method::PUT, PATH, Some(replace), ADMIN)
            .await
            .status(),
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn agent_open_edits_distinguish_legacy_clients_and_explicit_reset() {
    let app = fixture(false).app;
    let mut limits = json!({"ordinary_relay_requests":5,"file_preview_concurrency":3});
    for invalid in [json!(0), json!(42), json!(1.5)] {
        limits["agent_open_concurrency"] = invalid;
        let patch = json!({"expected_revision":0, "concurrency":limits});
        assert_eq!(
            send(&app, Method::PATCH, PATH, Some(patch), ADMIN)
                .await
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    limits["agent_open_concurrency"] = 41.into();
    let patch = json!({"expected_revision":0, "concurrency":limits});
    let saved = response_json(send(&app, Method::PATCH, PATH, Some(patch), ADMIN).await).await;
    assert_eq!(saved["settings"]["concurrency"], limits);
    let mut legacy = saved["settings"].clone();
    legacy["concurrency"]
        .as_object_mut()
        .unwrap()
        .remove("agent_open_concurrency");
    legacy["concurrency"]["ordinary_relay_requests"] = 6.into();
    let put = json!({"expected_revision":1, "settings":legacy});
    let saved = response_json(send(&app, Method::PUT, PATH, Some(put), ADMIN).await).await;
    assert_eq!(
        saved["settings"]["concurrency"]["agent_open_concurrency"],
        41
    );
    assert_eq!(
        saved["settings"]["concurrency"]["ordinary_relay_requests"],
        6
    );

    let mut limits = legacy["concurrency"].clone();
    limits["file_preview_concurrency"] = 2.into();
    let patch = json!({"expected_revision":2, "concurrency":limits});
    let saved = response_json(send(&app, Method::PATCH, PATH, Some(patch), ADMIN).await).await;
    assert_eq!(
        saved["settings"]["concurrency"]["agent_open_concurrency"],
        41
    );
    assert_eq!(
        saved["settings"]["concurrency"]["file_preview_concurrency"],
        2
    );
    limits["agent_open_concurrency"] = Value::Null;
    let reset = json!({"expected_revision":3, "concurrency":limits});
    let saved = response_json(send(&app, Method::PATCH, PATH, Some(reset), ADMIN).await).await;
    assert_eq!(saved["settings"]["concurrency"], limits);
}

#[tokio::test]
async fn settings_patch_null_sections_refuse_in_contract_order_without_writes() {
    let fixture = fixture(false);
    let sections = [
        "concurrency",
        "model_budget",
        "usage_reporting",
        "defaults",
        "inactivity",
        "retention",
        "limits",
        "triggers",
        "marketplace",
    ];
    for (index, field) in sections.into_iter().enumerate() {
        let mut request = json!({"expected_revision": 0});
        request[field] = Value::Null;
        if let Some(next) = sections.get(index + 1) {
            request[*next] = Value::Null;
        }
        let response = send(&fixture.app, Method::PATCH, PATH, Some(request), ADMIN).await;
        assert_eq!(response.status().as_u16(), 422);
        let problem = response_json(response).await;
        assert_eq!(problem["code"], "invalid_request");
        assert_eq!(problem["field"], field);
        assert_eq!(problem["path"], field);
    }
    let empty = send(
        &fixture.app,
        Method::PATCH,
        PATH,
        Some(json!({"expected_revision": 0})),
        ADMIN,
    )
    .await;
    assert_eq!(empty.status().as_u16(), 422);
    let problem = response_json(empty).await;
    assert!(problem.get("field").is_none());
    assert!(problem.get("path").is_none());
    let current = response_json(send(&fixture.app, Method::GET, PATH, None, ADMIN).await).await;
    assert_eq!(current["revision"], 0);
}
