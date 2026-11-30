use super::*;
use axum::http::StatusCode;
use layer2_core::sandbox::store::{AgentProvenanceInventoryStore, MAX_PAGE_SIZE};
use public::request;

const PATH: &str = "/api/v1/agents/provenance";

async fn set_status(store: &MongoSandboxStore, index: usize, status: AgentStatus) {
    let id = AgentId(format!("agt_list_{index:04}"));
    let mut agent = store.get_agent(&id).await.unwrap().unwrap();
    agent.status = status;
    agent.creation_key = format!("manual:{id}");
    if status == AgentStatus::Paused {
        agent.ready_at = Some(NOW.into());
        agent.conversation.conversation_id = Some(format!("retained-{index}"));
        agent.conversation.runtime_generation = Some(1);
    }
    agent.conversation.last_seq = 1;
    agent.validate_conversation().unwrap();
    store
        .agents
        .replace_one(
            doc! {"_id":id.as_str()},
            crate::store::agents::agent_document(&agent).unwrap(),
        )
        .await
        .unwrap();
    store
        .agent_log
        .insert_one(
            log_document(&AgentLogEntry {
                agent_id: id,
                seq: 1,
                appended_at: NOW.into(),
                kind: AgentLogKind::Created {
                    workspace_id: agent.workspace_id,
                    worktree_id: agent.worktree_id,
                },
            })
            .unwrap(),
        )
        .await
        .unwrap();
}

async fn page(app: &axum::Router, query: &str, ids: &[&str], next: Option<&str>) {
    let (status, result) = request(app, &format!("{PATH}?{query}")).await;
    assert_eq!(status, StatusCode::OK, "{query}: {result}");
    let rows = result["items"].as_array().unwrap();
    let actual: Vec<_> = rows
        .iter()
        .map(|item| item["agent_id"].as_str().unwrap())
        .collect();
    assert_eq!(actual, ids, "{query}");
    assert_eq!(result["next"].as_str(), next, "{query}");
    for row in rows {
        assert_eq!(row["status"], "stopped");
        assert_eq!(row["creation_origin"], "manual");
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_provenance_omissions_preserve_cursor_and_lookahead_in_both_modes() {
    let f = fixture::Fixture::new(6, true).await;
    for index in 0..6 {
        set_status(
            &f.store,
            index,
            if index % 2 == 0 {
                AgentStatus::Paused
            } else {
                AgentStatus::Stopped
            },
        )
        .await;
    }
    f.store
        .sandboxes
        .delete_many(doc! {"_id":{"$in":["sbx_list_0000","sbx_list_0002","sbx_list_0004"]}})
        .await
        .unwrap();
    for batched in [false, true] {
        let app = f.app(batched, false);
        page(&app, "limit=1", &[], Some("agt_list_0000")).await;
        page(
            &app,
            "limit=2&cursor=agt_list_0000",
            &["agt_list_0001"],
            Some("agt_list_0002"),
        )
        .await;
        page(
            &app,
            "limit=2&cursor=agt_list_0002",
            &["agt_list_0003"],
            Some("agt_list_0004"),
        )
        .await;
        page(
            &app,
            "limit=2&cursor=agt_list_0004",
            &["agt_list_0005"],
            None,
        )
        .await;
        page(&app, "status=paused&limit=1", &[], Some("agt_list_0000")).await;
        page(
            &app,
            "status=paused&limit=1&cursor=agt_list_0000",
            &[],
            Some("agt_list_0002"),
        )
        .await;
        page(
            &app,
            "status=paused&limit=1&cursor=agt_list_0002",
            &[],
            None,
        )
        .await;
        page(
            &app,
            "channel_active=false&limit=1",
            &["agt_list_0001"],
            Some("agt_list_0001"),
        )
        .await;
        page(
            &app,
            "channel_active=false&limit=1&cursor=agt_list_0001",
            &["agt_list_0003"],
            Some("agt_list_0003"),
        )
        .await;
        let (status, _) = request(&app, &format!("{PATH}?sandbox=sbx_list_0000")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_provenance_omissions_accept_full_scan_and_recheck_omitted_lookahead() {
    let count = usize::from(MAX_PAGE_SIZE);
    let f = fixture::Fixture::new(count + 2, true).await;
    set_status(&f.store, count, AgentStatus::Stopped).await;
    set_status(&f.store, count + 1, AgentStatus::Stopped).await;
    let last = format!("agt_list_{:04}", count - 1);
    let lookahead = format!("sbx_list_{count:04}");
    let complete_id = format!("agt_list_{:04}", count + 1);
    let complete_parent = format!("sbx_list_{:04}", count + 1);
    let original = f
        .store
        .sandboxes
        .find_one(doc! {"_id":&lookahead})
        .await
        .unwrap()
        .unwrap();
    f.store
        .sandboxes
        .delete_many(doc! {"_id":{"$ne":complete_parent}})
        .await
        .unwrap();
    for (batched, store) in [(false, &f.legacy), (true, &f.store)] {
        let app = f.app(batched, false);
        page(&app, &format!("limit={count}"), &[], Some(&last)).await;
        page(
            &app,
            &format!("limit={count}&cursor={last}"),
            &[&complete_id],
            None,
        )
        .await;
        let owner = identity::owner(0);
        let scan = store
            .scan_personal_agent_provenance_inventory(
                &owner,
                &AgentListQuery::default(),
                &PageRequest::new(MAX_PAGE_SIZE, None).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(scan.omitted.len(), count + 1);
        assert_eq!(scan.omitted[count - 1].agent.id.as_str(), last);
        store
            .revalidate_personal_agent_provenance_omissions(&scan.omitted, MAX_PAGE_SIZE)
            .await
            .unwrap();
        f.store
            .sandboxes
            .insert_one(original.clone())
            .await
            .unwrap();
        assert!(matches!(
            store
                .revalidate_personal_agent_provenance_omissions(&scan.omitted, MAX_PAGE_SIZE)
                .await,
            Err(ResourceAccessStoreError::Conflict)
        ));
        let repaired_id = format!("agt_list_{count:04}");
        page(
            &app,
            &format!("limit=2&cursor={last}"),
            &[&repaired_id, &complete_id],
            None,
        )
        .await;
        f.store
            .sandboxes
            .delete_one(doc! {"_id":&lookahead})
            .await
            .unwrap();
    }
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_provenance_omissions_refuse_changed_cursor_authority_and_malformed_sources() {
    let f = fixture::Fixture::new(2, true).await;
    let sandbox = "sbx_list_0000";
    let agent = "agt_list_0000";
    let tree = "wkt_list_0000";
    let snapshot = f
        .store
        .resource_access_snapshot(&ResourceTarget::Agent {
            agent_id: AgentId(agent.into()),
        })
        .await
        .unwrap();
    f.store
        .mutate_share(mutation(&snapshot, "retained-policy", ShareMode::View))
        .await
        .unwrap();
    let policy = f
        .store
        .resource_policies
        .find_one_and_delete(doc! {"_id":sandbox})
        .await
        .unwrap()
        .unwrap();
    let share = f
        .store
        .resource_shares
        .find_one_and_delete(doc! {"sandbox_id":sandbox})
        .await
        .unwrap()
        .unwrap();
    let parent = f
        .store
        .sandboxes
        .find_one_and_delete(doc! {"_id":sandbox})
        .await
        .unwrap()
        .unwrap();
    f.store
        .sandboxes
        .delete_one(doc! {"_id":"sbx_list_0001"})
        .await
        .unwrap();
    let owner = identity::owner(0);
    for (batched, store) in [(false, &f.legacy), (true, &f.store)] {
        let app = f.app(batched, false);
        let scan = store
            .scan_personal_agent_provenance_inventory(
                &owner,
                &AgentListQuery::default(),
                &PageRequest::new(1, None).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(scan.omitted.len(), 2);
        assert_eq!(scan.omitted[0].agent.id.as_str(), agent);
        for (collection, record) in [
            (&f.store.resource_policies, policy.clone()),
            (&f.store.resource_shares, share.clone()),
        ] {
            let result = collection.insert_one(record).await.unwrap();
            assert!(matches!(
                store
                    .revalidate_personal_agent_provenance_omissions(&scan.omitted, 1)
                    .await,
                Err(ResourceAccessStoreError::Conflict)
            ));
            assert_eq!(
                request(&app, &format!("{PATH}?limit=1")).await.0,
                StatusCode::SERVICE_UNAVAILABLE
            );
            collection
                .delete_one(doc! {"_id":result.inserted_id})
                .await
                .unwrap();
        }
        let original = f
            .store
            .agents
            .find_one_and_update(
                doc! {"_id":agent},
                doc! {"$set":{"owner":"different-owner","record.owner":"different-owner"}},
            )
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            store
                .revalidate_personal_agent_provenance_omissions(&scan.omitted, 1)
                .await,
            Err(ResourceAccessStoreError::Conflict)
        ));
        f.store
            .agents
            .replace_one(doc! {"_id":agent}, original)
            .await
            .unwrap();
        let original = f
            .store
            .worktrees
            .find_one_and_update(
                doc! {"_id":tree},
                doc! {"$inc":{"revision":1_i64,"record.revision":1_i64}},
            )
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            store
                .revalidate_personal_agent_provenance_omissions(&scan.omitted, 1)
                .await,
            Err(ResourceAccessStoreError::Conflict)
        ));
        f.store.worktrees.update_one(doc! {"_id":tree}, doc! {"$set":{"record.workspace_id":"wrong-workspace","workspace_id":"wrong-workspace"}}).await.unwrap();
        assert_eq!(
            request(&app, &format!("{PATH}?limit=1")).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        f.store
            .worktrees
            .replace_one(doc! {"_id":tree}, original)
            .await
            .unwrap();
        let mut corrupt = parent.clone();
        corrupt.remove("record");
        f.store.sandboxes.insert_one(corrupt).await.unwrap();
        assert_eq!(
            request(&app, &format!("{PATH}?limit=1")).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        f.store
            .sandboxes
            .delete_one(doc! {"_id":sandbox})
            .await
            .unwrap();
    }
    f.close().await;
}
