use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use layer1_public::{
    rest::{hierarchy_router, HierarchyState},
    AuthenticatedSubject,
};
use layer2_core::{
    profiles::store::InMemoryProfileStore,
    sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxPolicy, SandboxService,
        WorkspaceService,
    },
};
use std::sync::atomic::AtomicUsize;
use tower::ServiceExt as _;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn personal_sandbox_pages_use_authorized_counts_without_preliminary_child_counts() {
    let (admin, name) = database("personal_sandbox_pages").await;
    let preliminary_counts = Arc::new(AtomicUsize::new(0));
    let observed = preliminary_counts.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if matches!(
                event.command.get_str("aggregate"),
                Ok("workspaces" | "worktrees" | "agents")
            ) {
                observed.fetch_add(1, Ordering::Relaxed);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let (store, _) = fixture(&client, &name).await;
    for index in 0..101 {
        store
            .create_sandbox(retired_sandbox(&format!("sbx_retired_{index:03}")))
            .await
            .unwrap();
    }
    let mut other = retired_sandbox("sbx_other");
    other.owner = SubjectId::new("other");
    store.create_sandbox(other).await.unwrap();
    let store = Arc::new(store);
    let profiles = Arc::new(InMemoryProfileStore::default());
    let auth = crate::auth::AuthState::in_memory(
        crate::auth::AuthMode::Trusted {
            subject: "owner".into(),
        },
        None,
    );
    let state = HierarchyState::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store.clone())
            .with_resource_access(Arc::new(ResourceAccessService::new(store, auth))),
        Arc::new(
            crate::store::operation::MongoOperationStore::open_for_test(&client, &name)
                .await
                .unwrap(),
        ),
    );
    let router = hierarchy_router(state);
    let active = "sbx_shares";
    let retired: Vec<_> = (0..101)
        .map(|index| format!("sbx_retired_{index:03}"))
        .collect();
    let cases = [
        ("", retired[..100].to_vec(), Some(retired[99].as_str())),
        (
            "?cursor=sbx_retired_099",
            vec![retired[100].clone(), active.to_owned()],
            None,
        ),
        (
            "?status=retired&limit=100",
            retired[..100].to_vec(),
            Some(retired[99].as_str()),
        ),
        (
            "?status=retired&limit=100&cursor=sbx_retired_099",
            retired[100..].to_vec(),
            None,
        ),
        (
            "?status=retired&limit=20",
            retired[..20].to_vec(),
            Some(retired[19].as_str()),
        ),
        ("?limit=1", retired[..1].to_vec(), Some(retired[0].as_str())),
        ("?status=active&limit=100", vec![active.to_owned()], None),
        (
            "?exclude_retired=true&limit=100",
            vec![active.to_owned()],
            None,
        ),
    ];
    preliminary_counts.store(0, Ordering::Relaxed);
    for (query, expected, next) in cases {
        let mut request = Request::builder()
            .uri(format!("/api/v1/sandboxes{query}"))
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(SubjectId::new("owner")));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{query}");
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await.unwrap())
                .unwrap();
        let items = body["items"].as_array().unwrap();
        assert_eq!(
            items
                .iter()
                .map(|row| row["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(body["next"].as_str(), next, "{query}");
        for row in items {
            let count = u64::from(row["id"] == active);
            for key in ["workspace_count", "worktree_count", "agent_count"] {
                assert_eq!(row[key].as_u64(), Some(count), "{query} {key}");
            }
        }
    }
    admin.database(&name).drop().await.unwrap();
    assert_eq!(preliminary_counts.load(Ordering::Relaxed), 0);
}
