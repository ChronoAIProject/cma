use super::*;
use axum::http::StatusCode;
use public::request;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_inventory_batches_executing_receipts_and_refuses_a_corrupt_match() {
    use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
    let f = fixture::Fixture::new(1, true).await;
    let roots = (0..20)
        .map(|index| {
            let mut root = sandbox(&format!("sbx_{index}"));
            let mut lease = operation_lease(
                root.id.as_str(),
                layer2_core::sandbox::lifecycle::MajorOpKind::PauseSandbox,
                NOW,
            );
            lease.op_id = format!("scmd_{index:064x}");
            root.status = layer2_core::sandbox::SandboxStatus::Pausing;
            root.hydrate_operation_lease(Some(lease));
            root
        })
        .collect::<Vec<_>>();
    let page = roots.iter().collect::<Vec<_>>();
    f.meter.take();
    assert!(f
        .store
        .lifecycle_result_admissions(&page)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        f.meter.take().commands.get("sandbox_controls/find"),
        Some(&1)
    );
    f.store
        .sandbox_controls
        .insert_one(doc! {"_id":format!("scmd_{:064x}", 19)})
        .await
        .unwrap();
    assert!(matches!(
        f.store.lifecycle_result_admissions(&page).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_agent_list_keeps_missing_sandbox_and_deleted_rows_paginated() {
    let f = fixture::Fixture::new(3, true).await;
    let orphan = "agt_list_0001";
    let healthy_deleted = "agt_list_0002";
    f.store
        .agents
        .update_many(
            doc! {"_id":{"$in":[orphan, healthy_deleted]}},
            doc! {"$set":{
                "status":"deleted","work_pending":false,
                "record.status":"deleted","record.deleted_at":NOW
            }},
        )
        .await
        .unwrap();
    f.store
        .sandboxes
        .delete_one(doc! {"_id":"sbx_list_0001"})
        .await
        .unwrap();

    for batched in [true, false] {
        let app = f.app(batched, false);
        let (status, mixed) = request(&app, "/api/v1/agents?limit=2").await;
        assert_eq!(status, StatusCode::OK, "{mixed}");
        assert_eq!(mixed["items"].as_array().unwrap().len(), 2);
        assert_eq!(mixed["items"][0]["id"], "agt_list_0000");
        assert_eq!(mixed["items"][1]["id"], orphan);
        assert_eq!(mixed["items"][1]["availability"], "sandbox_missing");
        assert!(mixed["next"].is_string());

        let (status, first) = request(&app, "/api/v1/agents?limit=1").await;
        assert_eq!(status, StatusCode::OK, "{first}");
        assert_eq!(first["items"][0]["id"], "agt_list_0000");
        let cursor = first["next"].as_str().unwrap();
        let (status, second) =
            request(&app, &format!("/api/v1/agents?limit=1&cursor={cursor}")).await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_eq!(second["items"].as_array().unwrap().len(), 1);
        assert_eq!(second["items"][0]["id"], orphan);
        assert_eq!(second["items"][0]["status"], "deleted");
        assert_eq!(second["items"][0]["availability"], "sandbox_missing");
        assert!(second["items"][0].get("runtime_metadata").is_none());
        let cursor = second["next"].as_str().unwrap();
        let (status, last) =
            request(&app, &format!("/api/v1/agents?limit=1&cursor={cursor}")).await;
        assert_eq!(status, StatusCode::OK, "{last}");
        assert_eq!(last["items"][0]["id"], healthy_deleted);
        assert_eq!(last["items"][0]["status"], "deleted");
        assert!(last["items"][0].get("availability").is_none());
        assert!(last.get("next").is_none());
        let (status, scoped) =
            request(&app, "/api/v1/agents?status=deleted&sandbox=sbx_list_0001").await;
        assert_eq!(status, StatusCode::OK, "{scoped}");
        assert_eq!(scoped["items"][0]["availability"], "sandbox_missing");
    }

    // An absent root permits no fallback when the remaining child records
    // disagree about the owner.
    f.store
        .workspaces
        .update_one(
            doc! {"_id":"wks_list_0001"},
            doc! {"$set":{"owner":"other-test-owner","record.owner":"other-test-owner"}},
        )
        .await
        .unwrap();
    let (status, body) = request(&f.app(true, false), "/api/v1/agents").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(body.get("items").is_none());
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn personal_agent_list_counts_driver_retries_and_refuses_partial_reads() {
    let f = fixture::Fixture::new(201, false).await;
    let app = f.app(true, false);
    let admin = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
        .await
        .unwrap();
    let agents_namespace = format!("{}.{}", f.name, f.store.agents.name());
    for (path, provenance) in [
        ("/api/v1/agents", false),
        ("/api/v1/agents/provenance?limit=200", true),
    ] {
        let expected = request(&app, path).await;
        assert_eq!(expected.0, StatusCode::OK);
        for times in [1, 2] {
            admin
                .database("admin")
                .run_command(doc! {
                    "configureFailPoint":"failCommand", "mode":{"times":times},
                    "data":{"failCommands":["aggregate"],"appName":&f.app_name,
                        "namespace":&agents_namespace,"errorCode":91_i32},
                })
                .await
                .unwrap();
            f.meter.take();
            let result = request(&app, path).await;
            let stats = f.meter.take();
            admin
                .database("admin")
                .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
                .await
                .unwrap();
            println!("AGENT_LIST_RETRY path={path} injected={times} stats={stats:?}");
            assert_eq!(stats.failed, times as usize);
            if times == 1 {
                assert_eq!(result, expected);
                assert_eq!(
                    stats.commands.get("agents/aggregate"),
                    Some(&if provenance { 4 } else { 2 })
                );
            } else {
                assert_eq!(result.0, StatusCode::SERVICE_UNAVAILABLE);
                assert!(result.1.get("items").is_none());
                assert_eq!(stats.commands.get("agents/aggregate"), Some(&2));
            }
            assert!(stats.count() <= 10);
        }
        assert_eq!(request(&app, path).await, expected);
    }
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_agent_list_counts_byte_limited_getmore_without_exposing_private_sources() {
    let f = fixture::Fixture::new(201, false).await;
    // Retained sources are larger than their public list projection. Preserve
    // and decode the complete originals, and exercise the driver's byte boundary.
    f.store
        .agents
        .update_many(
            doc! {},
            doc! {"$set":{"record.profile.content.system_prompt":"p".repeat(32*1024)}},
        )
        .await
        .unwrap();
    let message = layer2_core::sandbox::FirstMessageRecord::new(
        "large-list-message",
        "m".repeat(64 * 1024),
        NOW,
    )
    .unwrap();
    f.store.agents.update_many(doc!{}, doc!{"$set":{"record.conversation.first_message":crate::store::sandbox_mongo::record_bson(&message).unwrap()}}).await.unwrap();
    let expected = request(&f.app(false, false), "/api/v1/agents").await;
    assert_eq!(expected.0, StatusCode::OK);
    let app = f.app(true, false);
    f.meter.take();
    assert_eq!(request(&app, "/api/v1/agents").await, expected);
    let stats = f.meter.take();
    println!("AGENT_LIST_LARGE limit=200 stats={stats:?}");
    assert!(stats.commands.get("agents/getMore").copied().unwrap_or(0) >= 2);
    assert!(
        stats.count() <= 10,
        "byte-limited pages still include all getMore commands"
    );
    assert!(expected.1.to_string().len() < 512 * 1024);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_agent_list_preserves_sources_near_the_bson_document_ceiling() {
    let f = fixture::Fixture::new(1, false).await;
    let mut source = f.store.agents.find_one(doc! {}).await.unwrap().unwrap();
    let target_bytes = 16 * 1024 * 1024 - 32;
    source
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("profile")
        .unwrap()
        .get_document_mut("content")
        .unwrap()
        .insert("system_prompt", "");
    let padding = target_bytes - source.to_vec().unwrap().len();
    source
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("profile")
        .unwrap()
        .get_document_mut("content")
        .unwrap()
        .insert("system_prompt", "p".repeat(padding));
    assert_eq!(source.to_vec().unwrap().len(), target_bytes);
    f.store.agents.replace_one(doc! {}, source).await.unwrap();
    let expected = request(&f.app(false, false), "/api/v1/agents").await;
    assert_eq!(expected.0, StatusCode::OK);
    f.meter.take();
    assert_eq!(
        request(&f.app(true, false), "/api/v1/agents").await,
        expected
    );
    let stats = f.meter.take();
    println!("AGENT_LIST_BSON_CEILING source_bytes={target_bytes} stats={stats:?}");
    assert_eq!(stats.failed, 0);
    assert!(stats.count() <= 10, "near-limit source getMore must count");
    assert!(expected.1.to_string().len() < 16 * 1024);
    f.close().await;
}
