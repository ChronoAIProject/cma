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
    let retired: Vec<_> = (0..101)
        .map(|index| {
            (
                format!("sbx_page_{index:03}_retired"),
                SandboxStatus::Retired,
            )
        })
        .collect();
    for (id, _) in &retired {
        store.create_sandbox(retired_sandbox(id)).await.unwrap();
    }
    let mut extra_active = sandbox("sbx_page_010_active");
    extra_active.name = "Active fixture".into();
    store.create_sandbox(extra_active.clone()).await.unwrap();
    let mut provisioning = provisioning_sandbox("sbx_page_075_provisioning");
    provisioning.name = "Provisioning fixture".into();
    store.create_sandbox(provisioning.clone()).await.unwrap();
    let mut other = retired_sandbox("sbx_other");
    other.owner = SubjectId::new("other");
    store.create_sandbox(other).await.unwrap();
    let store = Arc::new(store);
    let profiles = Arc::new(InMemoryProfileStore::default());
    let auth = crate::auth::AuthState::in_memory(
        crate::auth::http_projection::PROJECTION,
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
    let with_children = "sbx_shares";
    let mut all = retired.clone();
    let mut active = vec![
        (extra_active.id.to_string(), SandboxStatus::Active),
        (with_children.to_owned(), SandboxStatus::Active),
    ];
    let mut visible = active.clone();
    visible.push((provisioning.id.to_string(), SandboxStatus::Provisioning));
    all.extend(visible.iter().cloned());
    for inventory in [&mut all, &mut active, &mut visible] {
        inventory.sort_by(|left, right| left.0.cmp(&right.0));
    }
    let cases = [
        ("", 100, &all),
        ("limit=100&status=retired", 100, &retired),
        ("limit=20&status=retired", 20, &retired),
        ("limit=1", 1, &all),
        ("limit=1&status=active", 1, &active),
        ("limit=1&exclude_retired=true", 1, &visible),
    ];
    preliminary_counts.store(0, Ordering::Relaxed);
    for (filter, limit, expected) in cases {
        let mut cursor = None;
        let mut pages = expected.chunks(limit).peekable();
        while let Some(expected_page) = pages.next() {
            let mut query = filter.to_owned();
            if let Some(cursor) = &cursor {
                if !query.is_empty() {
                    query.push('&');
                }
                query.push_str(&format!("cursor={cursor}"));
            }
            let uri = if query.is_empty() {
                "/api/v1/sandboxes".to_owned()
            } else {
                format!("/api/v1/sandboxes?{query}")
            };
            let mut request = Request::builder().uri(uri).body(Body::empty()).unwrap();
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
            assert_eq!(items.len(), expected_page.len(), "{query}");
            for (row, (id, status)) in items.iter().zip(expected_page) {
                assert_eq!(row["id"], id.as_str(), "{query}");
                assert_eq!(row["status"], status.name(), "{query}");
                let count = u64::from(id == with_children);
                for key in ["workspace_count", "worktree_count", "agent_count"] {
                    assert_eq!(row[key].as_u64(), Some(count), "{query} {key}");
                }
            }
            let next = pages
                .peek()
                .map(|_| expected_page.last().unwrap().0.as_str());
            assert_eq!(body["next"].as_str(), next, "{query}");
            cursor = body["next"].as_str().map(str::to_owned);
        }
    }
    admin.database(&name).drop().await.unwrap();
    assert_eq!(preliminary_counts.load(Ordering::Relaxed), 0);
}
