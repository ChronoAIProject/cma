use super::*;
use std::sync::Mutex;

pub(super) async fn claimed_workspace(f: &Fixture, sandbox_id: &str) -> (Sandbox, Workspace) {
    let parent = sandbox(sandbox_id);
    f.independent.create_sandbox(parent.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let placed = f
        .independent
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(shard)}},
        )
        .await
        .unwrap();
    assert_eq!(placed.matched_count, 1);
    let child = workspace(&parent);
    f.independent.create_workspace(child.clone()).await.unwrap();
    let claimed = f
        .independent
        .claim_workspace_work(&child.id, "worker", now(), work_lease_deadline())
        .await
        .unwrap()
        .unwrap();
    let parent = f
        .independent
        .get_sandbox(&parent.id)
        .await
        .unwrap()
        .unwrap();
    let (lease, originating) = f.independent.workspace_operation(&claimed).await.unwrap();
    assert_eq!(
        lease.op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::CreateWorkspace
    );
    assert_eq!(lease.op_fence, 1);
    assert_eq!(originating, 1);
    assert_eq!(lease.owner_member, "worker");
    (parent, claimed)
}

async fn row(rows: &mongodb::Collection<Document>, id: &str) -> Document {
    rows.find_one(doc! {"_id": id}).await.unwrap().unwrap()
}

fn increment(row: &mut Document, field: &str, delta: i64) {
    let before = row.get_i64(field).unwrap_or(0);
    row.insert(field, before + delta);
}

fn failpoint_count(reply: &Document) -> i64 {
    reply
        .get_i64("count")
        .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
}

async fn configure(f: &Fixture, command: &str) -> i64 {
    f.reset_trace();
    let reply = f
        .admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":1_i32},
            "data":{"failCommands":[command], "appName":&f.app, "errorCode":112_i32,
                "errorLabels":["TransientTransactionError"]}
        })
        .await
        .unwrap();
    failpoint_count(&reply)
}

async fn verify_retry(f: &Fixture, command: &str, configured: i64) {
    let reply = f
        .admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand", "mode":"off"})
        .await
        .unwrap();
    assert_eq!(failpoint_count(&reply), configured + 1);
    let starts = f.starts();
    assert_fresh_transactions(&starts, 2);
    let events = f.events.lock().unwrap();
    for (index, start) in starts.iter().enumerate() {
        let parent_writes = events
            .iter()
            .filter(|event| {
                let CommandEvent::Started(event) = event else {
                    return false;
                };
                event.command.get_str("update").ok() == Some("sandboxes")
                    && event.command.get("lsid") == start.get("lsid")
                    && event.command.get("txnNumber") == start.get("txnNumber")
                    && event.command.get_array("updates").is_ok_and(|writes| {
                        writes.iter().any(|write| {
                            write
                                .as_document()
                                .and_then(|write| write.get_document("u").ok())
                                .and_then(|update| update.get_document("$inc").ok())
                                .is_some_and(|inc| {
                                    inc.get_i64("runtime_writer_claim_fence").ok() == Some(1)
                                })
                        })
                    })
            })
            .count();
        assert_eq!(
            parent_writes,
            if index == 0 && command == "update" {
                1
            } else {
                2
            }
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn workspace_parent_fence_renewal_retries_known_abort_at_default_settings() {
    for command in ["update", "commitTransaction"] {
        let f = Fixture::new().await;
        let (parent, claimed) = claimed_workspace(&f, "sbx_workspace_parent_abort").await;
        let store = f.store.clone().with_workspace_renewal_fence_reuse(false);
        assert!(!store.workspace_authority_retry);
        let mut expected_parent = row(&f.independent.sandboxes, parent.id.as_str()).await;
        let mut expected_child = row(&f.independent.workspaces, claimed.id.as_str()).await;
        let authority = WorkAuthority::new(
            ClaimedWork::Workspace(Box::new(claimed.clone())),
            Instant::now(),
        )
        .with_parent(parent.clone())
        .unwrap();
        let (original_lease, original_fence) =
            f.independent.workspace_operation(&claimed).await.unwrap();
        tokio::time::sleep(Duration::from_millis(25)).await;
        let configured = configure(&f, command).await;
        let granted = Mutex::new(None);
        let mut effects = 0;
        let result = crate::store::work_publication::scope(
            &store,
            authority.run(
                async {
                    effects += 1;
                    Ok(())
                },
                || async {
                    let grant = store
                        .renew_workspace_authority(&claimed, &now(), &work_lease_deadline())
                        .await?;
                    *granted.lock().unwrap() = grant.clone();
                    Ok(grant)
                },
            ),
        )
        .await;
        verify_retry(&f, command, configured).await;
        result.unwrap();
        assert_eq!(effects, 1);
        let grant = granted.into_inner().unwrap().unwrap();
        assert!(grant.valid_for > Duration::ZERO);
        // The transaction opener and explicit renewal parent write each increment
        // once in a successful transaction. The aborted attempt contributes zero.
        increment(&mut expected_parent, "runtime_writer_claim_fence", 2);
        assert_eq!(
            row(&f.independent.sandboxes, parent.id.as_str()).await,
            expected_parent
        );
        increment(&mut expected_child, "work_publication_fence", 1);
        let (renewed, originating) = f.independent.workspace_operation(&claimed).await.unwrap();
        assert_eq!(originating, original_fence);
        assert!(renewed.lease_until_ms > original_lease.lease_until_ms);
        let grant_until = mongodb::bson::DateTime::parse_rfc3339_str(&grant.expires_at)
            .unwrap()
            .timestamp_millis();
        assert!((0..1000).contains(&(renewed.lease_until_ms - grant_until)));
        let mut expected_lease = original_lease;
        expected_lease.lease_until_ms = renewed.lease_until_ms;
        assert_eq!(renewed, expected_lease);
        expected_child.insert(
            "op_lease",
            mongodb::bson::serialize_to_document(&expected_lease).unwrap(),
        );
        expected_child.insert("work_lease_expires_at", &grant.expires_at);
        expected_child
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("work")
            .unwrap()
            .get_document_mut("lease")
            .unwrap()
            .insert("expires_at", &grant.expires_at);
        assert_eq!(
            row(&f.independent.workspaces, claimed.id.as_str()).await,
            expected_child
        );
        let mut expected = claimed.clone();
        expected.hydrate_operation_lease(None);
        expected.work.lease.as_mut().unwrap().expires_at = grant.expires_at;
        assert_eq!(
            f.independent.get_workspace(&claimed.id).await.unwrap(),
            Some(expected)
        );
        assert_eq!(
            f.independent.get_sandbox(&parent.id).await.unwrap(),
            Some(parent)
        );
        f.drop_database().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn workspace_parent_fence_save_retries_known_abort_at_default_settings() {
    for command in ["update", "commitTransaction"] {
        let f = Fixture::new().await;
        let (parent, claimed) = claimed_workspace(&f, "sbx_workspace_parent_abort").await;
        let store = f.store.clone().with_workspace_renewal_fence_reuse(false);
        assert!(!store.workspace_authority_retry);
        let authority = WorkAuthority::new(
            ClaimedWork::Workspace(Box::new(claimed.clone())),
            Instant::now(),
        )
        .with_parent(parent.clone())
        .unwrap();
        let prepared = crate::store::work_publication::scope(
            &store,
            authority.run(
                async {
                    let mut expected_parent =
                        row(&f.independent.sandboxes, parent.id.as_str()).await;
                    let mut expected_child =
                        row(&f.independent.workspaces, claimed.id.as_str()).await;
                    let mut next = f.independent.get_workspace(&claimed.id).await?.unwrap();
                    assert_eq!(next.revision, claimed.revision);
                    let lease = claimed.work.lease.as_ref().unwrap();
                    assert!(next.work.owns(&lease.holder, lease.fence));
                    next.work.execution =
                        Some(layer2_core::sandbox::ProvisioningExecution::default());
                    next.revision += 1;
                    let configured = configure(&f, command).await;
                    let result = store.save_workspace(claimed.revision, next.clone()).await;
                    verify_retry(&f, command, configured).await;
                    result?;
                    // One successful save writes the opener fence and body fence.
                    increment(&mut expected_parent, "runtime_writer_claim_fence", 2);
                    increment(&mut expected_child, "work_publication_fence", 2);
                    expected_child.extend(crate::store::workspaces::workspace_replacement_fields(
                        &next,
                    )?);
                    assert_eq!(
                        row(&f.independent.workspaces, claimed.id.as_str()).await,
                        expected_child
                    );
                    assert_eq!(
                        row(&f.independent.sandboxes, parent.id.as_str()).await,
                        expected_parent
                    );
                    Ok(next)
                },
                || async {
                    store
                        .renew_workspace_authority(&claimed, &now(), &work_lease_deadline())
                        .await
                },
            ),
        )
        .await
        .unwrap();
        assert_eq!(
            f.independent.get_workspace(&claimed.id).await.unwrap(),
            Some(prepared)
        );
        assert_eq!(
            f.independent.get_sandbox(&parent.id).await.unwrap(),
            Some(parent)
        );
        f.drop_database().await;
    }
}
