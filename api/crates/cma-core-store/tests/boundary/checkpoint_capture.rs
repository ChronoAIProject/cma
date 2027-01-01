use cma_core_store::work_schema::normalize_checkpoint_capture;
use mongodb::bson::{doc, Bson, Document};
use sha2::{Digest, Sha256};

#[test]
fn historical_capture_requires_exact_authority() {
    let operation = "sandbox-lifecycle-v1:sandbox:3";
    let capture_id = format!(
        "{:x}",
        Sha256::digest(b"sandbox-lifecycle-v1:sandbox:3:writer-hold:2")
    );
    let authority = doc! {
        "operation_id": operation, "generation": 3_i32, "requested_at": "retained time",
        "writer_resume_token": &capture_id, "writer_resume_generation": 2_i64,
    };
    let record = |capture: Document| {
        doc! {
            "id": "sandbox", "lifecycle": {"next_authority": 4_i64, "checkpoint_capture": capture},
        }
    };
    let mut exact = record(doc! {"authority": authority.clone(), "other": true});
    assert_eq!(normalize_checkpoint_capture(&mut exact), Ok(()));
    assert_eq!(
        exact,
        record(doc! {"other": true, "capture_id": &capture_id, "started_at": "retained time"})
    );
    for (field, value) in [
        ("writer_resume_generation", Bson::Null),
        ("generation", Bson::Int64(-1)),
        ("generation", Bson::Int32(4)),
        ("writer_resume_token", Bson::String("different".into())),
        ("operation_id", Bson::String("different".into())),
        ("extra", Bson::Boolean(true)),
    ] {
        let mut corrupt = authority.clone();
        corrupt.insert(field, value);
        let mut refused = record(doc! {"authority": corrupt});
        assert_eq!(
            normalize_checkpoint_capture(&mut refused),
            Err("invalid historical checkpoint capture authority".into())
        );
        assert_eq!(refused, record(doc! {}));
    }
    let mut collision = record(doc! {"authority": authority, "started_at": Bson::Null});
    assert!(normalize_checkpoint_capture(&mut collision).is_err());
    assert_eq!(collision, record(doc! {"started_at": Bson::Null}));
}

#[tokio::test]
async fn only_checkpoint_begin_reads_and_fences_the_workspaces() {
    use super::agent_log_legacy_proof::LentStore;
    use super::checkpoint_receipt::{capturing, workspace};
    use super::played_server::{page, refused, take, DATABASE};
    use cma_core_store::agent_log_segments::transaction_scope::TransactionScope;
    use cma_core_store::lifecycle_execution::agents::LifecycleLoadError;
    use cma_core_store::lifecycle_transaction::checkpoint_capture::{
        validate_and_fence_begin_scoped, CheckpointCapture, LegacyCaptureReaders,
        ScopedCaptureReaders,
    };
    use cma_core_store::workspaces::{read_workspace, workspace_document};
    use layer2_core::sandbox::{store::SandboxStoreError, SandboxStatus};

    let (store, server) = LentStore::played(false).await;
    let workspaces = store.client.database(DATABASE).collection("workspaces");
    let capture = || CheckpointCapture {
        logs: store.logs(),
        workspaces: &workspaces,
    };
    let next = capturing();
    let mut current = next.clone();
    current.status = SandboxStatus::Active;
    current.lifecycle.checkpoint_capture = None;
    let legacy = || LegacyCaptureReaders {
        segmented: |_, _, _| panic!("the roster has no Agents"),
        fence_agent: |_, _, _, _| panic!("the roster has no Agents"),
    };
    let scoped = || ScopedCaptureReaders {
        workspaces: |store: &LentStore, sandbox, scope| {
            Box::pin(async move {
                store.step("workspace roster")?;
                assert_eq!(sandbox, &workspace().sandbox_id);
                let rows = scope
                    .find_page(
                        &store.client.database(DATABASE).collection("workspaces"),
                        doc! {"sandbox_id": sandbox.as_str()},
                        doc! {"_id": 1},
                        128,
                    )
                    .await
                    .map_err(cma_core_store::agent_log_segments::TransactionLogError::Driver)?;
                rows.iter()
                    .map(read_workspace)
                    .collect::<Result<_, _>>()
                    .map_err(Into::into)
            })
        },
        agent_fence: |_, _, _| panic!("the roster has no Agents"),
    };

    for exclusive in [false, true] {
        for (begins, matched) in [(false, true), (true, true), (true, false)] {
            if begins {
                let mut script = server.lock().unwrap();
                script.find(
                    "workspaces",
                    page(vec![workspace_document(&workspace()).unwrap()]),
                );
                script.unmatched = (!matched).then_some("workspaces");
            }
            let before = if begins { &current } else { &next };
            let mut session = store.session().await;
            let session_id = session.id().clone();
            let answer = if exclusive {
                let mut scope = TransactionScope::start(&mut session).await.unwrap();
                take(&server);
                validate_and_fence_begin_scoped(capture(), scoped(), before, &next, &[], &mut scope)
                    .await
            } else {
                session.start_transaction().await.unwrap();
                capture()
                    .validate_and_fence_begin(legacy(), before, &next, &[], &mut session)
                    .await
            };
            if matched {
                assert!(answer.is_ok());
            } else {
                assert!(matches!(
                    answer,
                    Err(LifecycleLoadError::Domain(SandboxStoreError::Conflict))
                ));
            }
            let commands = take(&server);
            if begins {
                let offset = usize::from(exclusive);
                assert_eq!(commands.len(), offset + 2);
                let find = &commands[offset];
                let update = &commands[offset + 1];
                assert_eq!(find.get_str("find").unwrap(), "workspaces");
                assert_eq!(
                    find.get_document("filter").unwrap(),
                    &doc! {"sandbox_id": current.id.as_str()}
                );
                assert_eq!(find.get_document("sort").unwrap(), &doc! {"_id": 1_i32});
                assert_eq!(update.get_str("update").unwrap(), "workspaces");
                assert_eq!(find.get_document("lsid").unwrap(), &session_id);
                assert_eq!(update.get_document("lsid").unwrap(), &session_id);
                assert_eq!(
                    find.get_i64("txnNumber").unwrap(),
                    update.get_i64("txnNumber").unwrap()
                );
                assert!(!find.get_bool("autocommit").unwrap());
                assert!(!update.get_bool("autocommit").unwrap());
                let writes = update.get_array("updates").unwrap();
                assert_eq!(writes.len(), 1);
                let write = writes[0].as_document().unwrap();
                let mut filter = doc! {"_id": workspace().id.as_str(), "document_schema_version": 1_i64, "revision": 1_i64};
                if exclusive {
                    filter.insert("sandbox_id", current.id.as_str());
                    filter.insert(
                        "document_schema_version",
                        cma_core_store::work_schema::envelope::versions(),
                    );
                }
                assert_eq!(write.get_document("q").unwrap(), &filter);
                assert_eq!(
                    write.get_document("u").unwrap(),
                    &doc! {"$inc": {"checkpoint_capture_fence": 1_i64}}
                );
            } else {
                assert!(commands.is_empty());
            }
            session.abort_transaction().await.unwrap();
            take(&server);
        }
    }

    for (reply, driver) in [(refused(), true), (page(vec![Document::new()]), false)] {
        server.lock().unwrap().find("workspaces", reply);
        let mut session = store.session().await;
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        take(&server);
        let answer =
            validate_and_fence_begin_scoped(capture(), scoped(), &current, &next, &[], &mut scope)
                .await;
        if driver {
            assert!(matches!(
                answer,
                Err(LifecycleLoadError::Driver(error))
                    if matches!(error.kind.as_ref(), mongodb::error::ErrorKind::Command(command) if command.code == 13)
            ));
        } else {
            assert!(matches!(
                answer,
                Err(LifecycleLoadError::Domain(SandboxStoreError::Corrupt(_)))
            ));
        }
        let commands = take(&server);
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[1].get_str("find").unwrap(), "workspaces");
        scope.release().abort_transaction().await.unwrap();
        take(&server);
    }
}
