use super::*;
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn paused_delete_http_parity_refuses_settles_and_replays() {
    use axum::http::StatusCode;
    use layer1_public::rest::{HierarchyState, hierarchy_router};
    use layer2_core::profiles::store::InMemoryProfileStore;
    use layer2_core::sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxPolicy, SandboxService,
        WorkspaceService,
    };
    use mongodb::bson::Document;

    for (resource, terminal) in [("agents", "deleted"), ("workspaces", "removed")] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let admitted = harness.admit("paused-delete-parity", Vec::new()).await;
        assert_eq!(
            fixture.run(&fixture.candidate(&admitted.id).await).await,
            ScheduleOutcome::Completed
        );
        let agent = harness.stored(&admitted.id).await;
        let home = boundaries::seed_paused_delete_parent(&fixture, &agent).await;
        let database = &fixture.database;
        let ledger = Arc::new(
            MongoOperationStore::open_for_test(database.client(), database.name())
                .await
                .unwrap(),
        );
        let profiles = Arc::new(InMemoryProfileStore::default());
        let routes = crate::projections::AgentProjectionServices::new(
            layer1_public::agent_page::AgentPageOrigin::new("http://localhost").unwrap(),
            harness.store.clone(),
            profiles.clone(),
            harness.registry.clone(),
            Arc::new(Resources),
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        )
        .router(ledger.clone())
        .merge(hierarchy_router(HierarchyState::new(
            SandboxService::new(
                harness.store.clone(),
                profiles.clone(),
                SandboxPolicy::default(),
                Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            ),
            WorkspaceService::new(harness.store.clone(), profiles),
            HierarchyReadService::new(harness.store.clone()),
            ledger,
        )));
        let target = if resource == "agents" {
            agent.id.as_str()
        } else {
            agent.workspace_id.as_str()
        };
        let uri = format!("/api/v1/{resource}/{target}");
        let sandboxes = database.collection::<Document>("sandboxes");
        let sandbox = doc! {"_id": agent.sandbox_id.as_str()};
        let original_parent = sandboxes.find_one(sandbox.clone()).await.unwrap().unwrap();
        let agents = database.collection::<Document>("agents");
        let agent_filter = doc! {"_id": agent.id.as_str()};
        let original_agent = fixture.row(&agent.id).await;
        if resource == "agents" {
            assert_eq!(
                sandboxes
                    .update_one(sandbox.clone(), doc! {"$set": {"op_lease.op_fence": 0_i64}})
                    .await
                    .unwrap()
                    .modified_count,
                1,
            );
        } else {
            // Startup publication keeps the Ready receipt and clears the pending Open payload.
            assert_eq!(
                agents
                    .update_one(
                        agent_filter.clone(),
                        doc! {"$unset": {"startup_ready_receipt": "", "startup_open_payload": ""}},
                    )
                    .await
                    .unwrap()
                    .modified_count,
                1,
            );
        }

        let read_rows = async || {
            let mut rows = Vec::new();
            for (collection, id) in [
                ("agents", agent.id.as_str()),
                ("workspaces", agent.workspace_id.as_str()),
                ("worktrees", agent.worktree_id.as_str()),
                ("sandboxes", agent.sandbox_id.as_str()),
            ] {
                rows.push(
                    database
                        .collection::<Document>(collection)
                        .find_one(doc! {"_id": id})
                        .await
                        .unwrap()
                        .unwrap(),
                );
            }
            rows
        };
        let requests = harness.backend.requests().await.len();
        let before = read_rows().await;
        let (refused, problem) =
            paused_delete_http_response(&routes, &uri, &agent.owner, "refused-delete").await;
        assert_eq!(
            refused,
            StatusCode::SERVICE_UNAVAILABLE,
            "{resource}: {problem:?}"
        );
        let problem: Value = serde_json::from_slice(&problem).unwrap();
        assert_eq!(problem["status"], refused.as_u16());
        assert!(problem["code"].is_string());
        assert_eq!(read_rows().await, before);

        if resource == "agents" {
            sandboxes
                .replace_one(sandbox, original_parent)
                .await
                .unwrap();
        } else {
            agents
                .replace_one(agent_filter, original_agent)
                .await
                .unwrap();
        }
        let (settled, body) =
            paused_delete_http_response(&routes, &uri, &agent.owner, "settled-delete").await;
        assert_eq!(settled, StatusCode::ACCEPTED, "{resource}: {body:?}");
        let stored = read_rows().await;
        assert_eq!(stored[0].get_str("status").unwrap(), "deleted");
        assert_eq!(stored[2].get_str("status").unwrap(), "removed");
        assert_eq!(stored[3].get_str("status").unwrap(), "paused");
        if resource == "workspaces" {
            let view: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(view["id"], target);
            assert_eq!(view["status"], terminal);
            assert_eq!(stored[1].get_str("status").unwrap(), terminal);
        } else {
            assert!(body.is_empty());
        }
        if resource == "agents" {
            boundaries::assert_paused_tombstones(&fixture, &agent, &home).await;
        } else {
            let workspace = harness
                .store
                .get_workspace(&agent.workspace_id)
                .await
                .unwrap()
                .unwrap();
            assert!(
                stored[3]
                    .get_array("pending_dir_tombstones")
                    .unwrap()
                    .iter()
                    .any(|row| {
                        let tombstone = row.as_document().unwrap();
                        tombstone.get_str("home_identity").ok() == Some(home.as_str())
                            && tombstone.get_str("path").ok() == Some(workspace.path.as_str())
                    })
            );
        }

        let (replayed, replay_body) =
            paused_delete_http_response(&routes, &uri, &agent.owner, "settled-delete").await;
        assert_eq!((replayed, replay_body), (settled, body));
        assert_eq!(read_rows().await, stored);
        assert_eq!(harness.backend.requests().await.len(), requests);
        println!(
            "PAUSED_DELETE_HTTP_PARITY {}",
            json!({
                "resource": resource,
                "refused": problem,
                "settled": { "status": settled.as_u16(), "resource_status": terminal },
                "replayed": { "status": replayed.as_u16(), "same_response": true },
                "terminal": terminal,
            })
        );
        fixture.database.drop().await.unwrap();
    }
}

async fn paused_delete_http_response(
    routes: &Router,
    uri: &str,
    owner: &layer2_core::SubjectId,
    key: &str,
) -> (axum::http::StatusCode, axum::body::Bytes) {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use layer2_core::{Authorization, Capability};
    use tower::ServiceExt;

    let mut request = Request::builder()
        .method(Method::DELETE)
        .uri(uri)
        .header("Idempotency-Key", key)
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(owner.clone()));
    request
        .extensions_mut()
        .insert(Authorization::new([Capability::UseOwnSandboxes]));
    let response = routes.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, body)
}
