use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use layer2_core::resource_access::{
    ResourceAccessService, ResourceAccessStore, ResourceShareStore, ResourceTarget, ShareMode,
};
use layer2_core::sandbox::store::SandboxStore as _;
use mongodb::{
    bson::{doc, Bson, Document},
    error::ErrorKind,
    options::{ClientOptions, Credential},
    Client, Database,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt as _;

use crate::auth::{attach_subject, AuthMode, AuthState};
use crate::store::{
    isolation::{role, verify},
    sandbox_mongo::MongoSandboxStore,
    sandbox_mongo_integration_tests::{resource_access_tests, sandbox},
};

const EXECUTION_GRANTS: &str = "resource_execution_grants_v1";

async fn runtime(uri: &str, database: &Database, grant: Document) -> Client {
    let name = grant.get_str("createRole").unwrap().to_owned();
    database.run_command(grant).await.unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    database
        .run_command(doc! {
            "createUser": &name, "pwd": &password,
            "roles": [{"role": &name, "db": database.name()}],
        })
        .await
        .unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.credential = Some(
        Credential::builder()
            .username(name)
            .password(password)
            .source(database.name().to_owned())
            .build(),
    );
    Client::with_options(options).unwrap()
}

async fn route(client: &Client, database: &str) -> Router {
    let store = MongoSandboxStore::open(client, database).await.unwrap();
    let auth = AuthState::in_memory(
        AuthMode::Trusted {
            subject: "owner".into(),
        },
        None,
    );
    layer1_public::rest::resource_access_router(Arc::new(ResourceAccessService::new(
        Arc::new(store),
        auth.clone(),
    )))
    .layer(axum::middleware::from_fn_with_state(auth, attach_subject))
}

async fn change(
    app: &Router,
    method: Method,
    path: &str,
    key: &str,
    body: Body,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("Idempotency-Key", key)
                .header("content-type", "application/json")
                .body(body)
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn isolated_role_can_downgrade_and_revoke_a_legacy_share() {
    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_share_role_{}", uuid::Uuid::new_v4().simple());
    let db = admin.database(&name);
    let seed = MongoSandboxStore::open(&admin, &name).await.unwrap();
    let seeded_sandbox = sandbox("sbx_share_role");
    let sandbox_id = seeded_sandbox.id.clone();
    seed.create_sandbox(seeded_sandbox).await.unwrap();
    let target = ResourceTarget::Sandbox {
        sandbox_id: sandbox_id.clone(),
    };
    let snapshot = seed.resource_access_snapshot(&target).await.unwrap();
    let share = seed
        .mutate_share(resource_access_tests::mutation(
            &snapshot,
            "seed-share",
            ShareMode::OrgRoles,
        ))
        .await
        .unwrap()
        .share;
    assert!(share.revoked_at.is_none());

    // Remove only the activation read so the control still opens the same store.
    let granted = role(&name);
    let mut missing_find = granted.clone();
    missing_find.insert("createRole", "runtime_without_execution_find");
    let permissions = missing_find
        .get_array_mut("privileges")
        .unwrap()
        .iter_mut()
        .filter_map(Bson::as_document_mut)
        .find(|entry| {
            entry
                .get_document("resource")
                .unwrap()
                .get_str("collection")
                .unwrap()
                == EXECUTION_GRANTS
        })
        .unwrap()
        .get_array_mut("actions")
        .unwrap();
    let before = permissions.len();
    permissions.retain(|action| action.as_str() != Some("find"));
    assert_eq!(permissions.len() + 1, before);

    let denied = runtime(&uri, &db, missing_find).await;
    let error = denied
        .database(&name)
        .collection::<Document>(EXECUTION_GRANTS)
        .find_one(doc! {"_id": "activation"})
        .await
        .unwrap_err();
    assert!(matches!(error.kind.as_ref(), ErrorKind::Command(command) if command.code == 13));
    let allowed = runtime(&uri, &db, granted).await;
    verify(&allowed.database(&name)).await.unwrap();

    let path = format!("/api/v1/resource-shares/sandbox/{sandbox_id}/{}", share.id);
    let patch =
        || Body::from(json!({"mode": "view", "expected_revision": share.revision}).to_string());
    let denied = route(&denied, &name).await;
    let (status, problem) = change(&denied, Method::PATCH, &path, "lower-share", patch()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
    assert_eq!(problem["code"], "resource_access_unavailable");
    let delete = format!("{path}?expected_revision={}", share.revision);
    let (status, problem) = change(
        &denied,
        Method::DELETE,
        &delete,
        "deny-revoke",
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
    assert_eq!(problem["code"], "resource_access_unavailable");
    assert_eq!(
        seed.resource_share(&share.id).await.unwrap(),
        Some(share.clone())
    );

    let allowed = route(&allowed, &name).await;
    let (status, lower) = change(&allowed, Method::PATCH, &path, "lower-share", patch()).await;
    assert_eq!(status, StatusCode::OK, "{lower}");
    assert_eq!(lower["share"]["mode"], "view");
    assert_eq!(lower["share"]["revision"], share.revision + 1);
    let delete = format!("{path}?expected_revision={}", share.revision + 1);
    let (status, revoked) = change(
        &allowed,
        Method::DELETE,
        &delete,
        "revoke-share",
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    let saved = seed.resource_share(&share.id).await.unwrap().unwrap();
    assert_eq!(saved.revision, share.revision + 2);
    assert_eq!(saved.mode, ShareMode::View);
    assert_eq!(
        saved.revoked_at.as_deref(),
        revoked["share"]["revoked_at"].as_str()
    );
    assert!(saved.revoked_at.is_some());
    assert_eq!(
        change(
            &allowed,
            Method::DELETE,
            &delete,
            "revoke-share",
            Body::empty()
        )
        .await,
        (StatusCode::OK, revoked)
    );

    for user in ["cma_am_runtime", "runtime_without_execution_find"] {
        db.run_command(doc! {"dropUser":user}).await.unwrap();
        db.run_command(doc! {"dropRole":user}).await.unwrap();
    }
    db.drop().await.unwrap();
}
