use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use cma_auth::request_audit::{self, Credential, VerifiedActor};
use layer1_public::{rest::admin, AuthenticatedCaller, AuthenticatedSubject};
use layer2_core::{
    profiles::store::InMemoryProfileStore,
    sandbox::{store::InMemorySandboxStore, SandboxOperatorService, StoredSandboxRetirement},
    ActivityService, Authorization, Caller, Capability, PlatformSettingsService,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

mod agent_lifecycle;
mod recorded_time;

const SETTINGS_PATH: &str = "/api/v1/admin/settings";
const ACTIVITY_PATH: &str = "/api/v1/admin/activity";
const ACTOR: &str = "fixture-admin";

async fn fixture_identity(mut request: Request, next: Next) -> Response {
    let (channel, credential) = match (
        request
            .headers()
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok()),
        request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    ) {
        (Some("cma_session=browser-fixture"), None) => {
            (ActivityChannel::Web, Credential::WebSession)
        }
        (None, Some("Bearer api-fixture")) => (ActivityChannel::Api, Credential::DirectBearer),
        _ => return StatusCode::UNAUTHORIZED.into_response(),
    };
    let subject = SubjectId::new(ACTOR);
    request_audit::bind(VerifiedActor {
        subject: subject.clone(),
        channel,
        credential,
        scope: "personal",
    })
    .await
    .expect("fixture identity can be bound");
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(subject.clone()));
    let authorization = Authorization::new([
        Capability::ConfigurePlatform,
        Capability::ReadActivityLog,
        Capability::UseOwnSandboxes,
    ]);
    request.extensions_mut().insert(authorization.clone());
    request
        .extensions_mut()
        .insert(AuthenticatedCaller(Caller::new(subject, authorization)));
    next.run(request).await
}

async fn fixture(client: &Client, name: &str, public_routes: Router) -> Router {
    let activity_store = crate::store::activity::open(client, name, Duration::from_secs(86400))
        .await
        .unwrap();
    let activity = ActivityService::new(Arc::new(activity_store));
    let settings_store = MongoPlatformSettingsStore::open(client, name)
        .await
        .unwrap();
    let settings = Arc::new(PlatformSettingsService::new(
        Arc::new(settings_store),
        activity.clone(),
    ));
    let sandboxes = Arc::new(InMemorySandboxStore::default());
    let operators = Arc::new(SandboxOperatorService::new(
        sandboxes.clone(),
        Arc::new(InMemoryProfileStore::default()),
        Arc::new(StoredSandboxRetirement::new(sandboxes)),
        activity.clone(),
    ));
    let recorder = crate::activity::ActivityRecorder::new(activity.clone());
    admin::router(admin::AdminState::new(settings, operators, activity))
        .merge(public_routes)
        .layer(middleware::from_fn(fixture_identity))
        .layer(middleware::from_fn_with_state(
            crate::activity::ingress::Admission::new(&recorder, None),
            crate::activity::ingress::audit,
        ))
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    web: bool,
    body: Value,
) -> (StatusCode, String, Value) {
    let (credential_header, value) = if web {
        (header::COOKIE, "cma_session=browser-fixture")
    } else {
        (header::AUTHORIZATION, "Bearer api-fixture")
    };
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(credential_header, value)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let request_id = response.headers()["x-request-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    (status, request_id, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
#[ignore = "requires disposable MongoDB"]
async fn web_and_api_settings_requests_share_the_activity_cursor_contract() {
    let (client, name) = database().await;
    let app = fixture(&client, &name, Router::new()).await;
    let (status, _, settings) = request(&app, "GET", SETTINGS_PATH, true, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let mut body =
        json!({"expected_revision":settings["revision"],"settings":settings["settings"]});
    let initial_revision = settings["revision"].as_u64().unwrap();
    let limit = &mut body["settings"]["limits"]["max_sandboxes_per_user"];
    *limit = json!(limit.as_u64().unwrap() + 1);
    let (status, web_id, web) = request(&app, "PUT", SETTINGS_PATH, true, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{web}");
    assert_eq!(web["revision"], initial_revision + 1);
    assert_eq!(web["settings"], body["settings"]);

    // Mongo stores recorded time at millisecond resolution.
    tokio::time::sleep(Duration::from_millis(2)).await;
    body["expected_revision"] = web["revision"].clone();
    let limit = &mut body["settings"]["limits"]["max_sandboxes_per_user"];
    *limit = json!(limit.as_u64().unwrap() + 1);
    let (status, api_id, api) = request(&app, "PUT", SETTINGS_PATH, false, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{api}");
    assert_eq!(api["revision"], initial_revision + 2);
    assert_eq!(api["settings"], body["settings"]);

    tokio::time::sleep(Duration::from_millis(2)).await;
    let (status, refused_id, _) = request(&app, "PUT", SETTINGS_PATH, false, body).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let filter = format!("{ACTIVITY_PATH}?view=summary&actor={ACTOR}&action=update&limit=1");
    let mut path = filter.clone();
    for (index, (id, channel, credential, outcome, code)) in [
        (&refused_id, "api", "bearer", "refused", 409),
        (&api_id, "api", "bearer", "succeeded", 200),
        (&web_id, "web", "web_session", "succeeded", 200),
    ]
    .into_iter()
    .enumerate()
    {
        let (status, _, page) = request(&app, "GET", &path, true, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        let row = &items[0];
        assert_eq!(row["actor"], ACTOR);
        assert_eq!(row["action"], "update");
        assert_eq!(row["request_id"], id.as_str());
        assert_eq!(row["channel"], channel);
        assert_eq!(row["credential_kind"], credential);
        assert_eq!(row["method"], "PUT");
        assert_eq!(row["route"], SETTINGS_PATH);
        assert_eq!(row["target"], json!({"kind":"resource","id":SETTINGS_PATH}));
        assert_eq!(row["outcome"]["status"], outcome);
        assert_eq!(row["http_status"], code);
        assert!(row["duration_ms"].is_u64());
        if index < 2 {
            path = format!("{filter}&cursor={}", page["next"].as_str().unwrap());
        } else {
            assert!(page["next"].is_null());
        }
    }
    let filter = format!("{ACTIVITY_PATH}?view=requests&actor={ACTOR}&action=update&limit=1");
    let mut path = filter.clone();
    for (index, (channel, code)) in [("api", 409), ("api", 200), ("web", 200)]
        .into_iter()
        .enumerate()
    {
        let (status, _, page) = request(&app, "GET", &path, true, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        let row = &items[0];
        assert_eq!(row["actor"], ACTOR);
        assert_eq!(row["method"], "PUT");
        assert_eq!(row["route"], SETTINGS_PATH);
        assert_eq!(row["channel"], channel);
        assert_eq!(row["http_status"], code);
        assert!(row["duration_ms"].is_u64());
        assert!(row["recorded_at"].is_string());
        for field in [
            "target",
            "detail",
            "request_id",
            "credential_kind",
            "actor_name",
        ] {
            assert!(row.get(field).is_none(), "{row}");
        }
        if index < 2 {
            path = format!("{filter}&cursor={}", page["next"].as_str().unwrap());
        } else {
            assert!(page["next"].is_null());
        }
    }
    client.database(&name).drop().await.unwrap();
}
