use std::{sync::Arc, time::Duration};

use axum::{http::StatusCode, Extension};
use layer2_core::resource_access::{
    CallerContext, CredentialContext, CredentialSource, MembershipError, OrganizationAuthority,
    OrganizationChoice, ResourceAccessService, ResourceActor,
};
use layer2_core::sandbox::store::SandboxEventStore;
use layer2_core::sandbox::{
    lifecycle::MajorOpKind, FixedSandboxCredentialPrerequisite, HierarchyReadService,
    SandboxPolicy, SandboxService,
};
use layer2_core::{Caller, DEFAULT_PROFILE_REVISION, DEFAULT_SANDBOX_PROFILE_ID};
use serde_json::{json, Value};

use super::{
    database, doc, Authorization, Capability, MongoProfileStore, MongoSandboxStore,
    SandboxEventKind, SandboxId, SandboxOrigin, SandboxStatus, SandboxStore, SubjectId,
    WorkspaceService,
};
use crate::store::sandbox_mongo_integration_tests::workspace_admission_tests::seed_fixture_default_profiles;
use cma_core_store::CoreStore;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn sandbox_create_uses_default_tokio_worker_stack() {
    const CHILD: &str = "CMA_TEST_SANDBOX_CREATE_DEFAULT_STACK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // The CI runner can set RUST_MIN_STACK. Remove it before libtest and
        // Tokio create any threads in the child.
        let module = module_path!().split_once("::").unwrap().1;
        let selector = format!("{module}::sandbox_create_uses_default_tokio_worker_stack");
        let output = tokio::time::timeout(
            Duration::from_secs(120),
            tokio::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", &selector])
                .env(CHILD, "1")
                .env_remove("RUST_MIN_STACK")
                .kill_on_drop(true)
                .output(),
        )
        .await
        .expect("default-stack Create subprocess timed out")
        .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed; 0 failed"),
            "default-stack Create subprocess exited with {}\n{stdout}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    assert!(std::env::var_os("RUST_MIN_STACK").is_none());
    let (client, name) = database("create_default_stack").await;
    let db = client.database(&name);
    assert!(db.list_collection_names().await.unwrap().is_empty());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    seed_fixture_default_profiles(&store).await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let profiles = Arc::new(MongoProfileStore::open(&client, &name).await.unwrap());
    let operations = Arc::new(
        crate::store::open_operation_ledger(&client, &name)
            .await
            .unwrap(),
    );
    let state = layer1_public::rest::HierarchyState::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store.clone())
            .with_detail_timings(true)
            .with_resource_access(Arc::new(ResourceAccessService::new(
                store.clone(),
                Arc::new(NoOrganization),
            ))),
        operations,
    );
    let owner = SubjectId::new("sandbox-create-default-stack-owner");
    let authorization =
        Authorization::new([Capability::CreateSandbox, Capability::UseOwnSandboxes]);
    let context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(owner.clone(), authorization.clone()),
        credential: CredentialContext {
            issuer: "fixture".into(),
            subject: owner.clone(),
            credential_id: "fixture-personal-session".into(),
        },
        actor: ResourceActor::Human {
            subject: owner.clone(),
        },
        memberships: vec![],
    };
    let app = layer1_public::rest::hierarchy_router(state)
        .layer(Extension(layer1_public::AuthenticatedSubject(
            owner.clone(),
        )))
        .layer(Extension(authorization))
        .layer(Extension(context));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();
    let response = http
        .post(format!("http://{addr}/api/v1/sandboxes"))
        .header("Idempotency-Key", "create-default-stack")
        .json(&json!({
            "sandbox_profile": {
                "id": DEFAULT_SANDBOX_PROFILE_ID,
                "revision": DEFAULT_PROFILE_REVISION,
            },
            "name": "default-stack",
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = SandboxId(body["id"].as_str().unwrap().into());
    let sandbox = store.get_sandbox(&id).await.unwrap().unwrap();
    assert_eq!(sandbox.owner, owner);
    assert_eq!(sandbox.origin, SandboxOrigin::Manual);
    assert_eq!(sandbox.status, SandboxStatus::Provisioning);
    assert_eq!(sandbox.profile.id.as_str(), DEFAULT_SANDBOX_PROFILE_ID);
    let lease = sandbox.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(store.sandboxes.count_documents(doc! {}).await.unwrap(), 1);
    let events = store.sandbox_events(&id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, SandboxEventKind::Created);

    let response = http
        .get(format!("http://{addr}/api/v1/sandboxes/{id}"))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let detail: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["id"], id.as_str());
    assert_eq!(detail["owner"], owner.as_str());
    assert_eq!(detail["status"], "provisioning");

    server.abort();
    db.drop().await.unwrap();
}

struct NoOrganization;

#[async_trait::async_trait]
impl OrganizationAuthority for NoOrganization {
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("personal Sandbox read unexpectedly requested organization choices")
    }

    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("personal Sandbox read unexpectedly requested organization context")
    }
}
