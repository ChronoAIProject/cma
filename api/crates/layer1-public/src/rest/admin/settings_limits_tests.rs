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
