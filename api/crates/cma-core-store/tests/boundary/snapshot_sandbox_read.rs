use cma_core_store::snapshot_sandbox_read::rules::snapshot_uses_batch;

#[test]
fn batch_requires_the_existing_snapshot_and_batch_switches() {
    assert!(!snapshot_uses_batch(false, false));
    assert!(!snapshot_uses_batch(false, true));
    assert!(!snapshot_uses_batch(true, false));
    assert!(snapshot_uses_batch(true, true));
}

#[tokio::test]
async fn children_keep_the_session_projection_and_first_refusal() {
    use super::played_server::{self, page, refused, take};
    use cma_core_store::snapshot_hierarchy::SnapshotError;
    use cma_core_store::snapshot_sandbox_read::read_children;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::{doc, Document};

    let (client, server) = played_server::start().await;
    let rows = client
        .database(played_server::DATABASE)
        .collection("children");
    let mut session = client.start_session().await.unwrap();
    let parse = |row: &Document| {
        let id = row.get_str("_id").unwrap();
        match id {
            "bad" => Err(SandboxStoreError::Corrupt("bad child".into())),
            "unvisited" => panic!("a later child was decoded after refusal"),
            good => Ok(good.to_owned()),
        }
    };
    let filter = doc! {"sandbox_id": "sbx_children"};
    let projection = doc! {"_id": 1};
    server
        .lock()
        .unwrap()
        .find("children", page(vec![doc! {"_id": "a"}, doc! {"_id": "b"}]));
    let answer = read_children::<_, SnapshotError>(
        &rows,
        filter.clone(),
        Some(projection.clone()),
        &mut session,
        parse,
    )
    .await
    .unwrap();
    assert_eq!(answer, ["a", "b"]);
    let sent = take(&server);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].get_document("filter").unwrap(), &filter);
    assert_eq!(sent[0].get_document("projection").unwrap(), &projection);
    assert_eq!(sent[0].get_document("sort").unwrap(), &doc! {"_id": 1});
    assert_eq!(sent[0].get_i32("maxTimeMS").unwrap(), 10_000);
    let lsid = sent[0].get_document("lsid").unwrap();

    server.lock().unwrap().find(
        "children",
        page(vec![
            doc! {"_id": "a"},
            doc! {"_id": "bad"},
            doc! {"_id": "unvisited"},
        ]),
    );
    let result =
        read_children::<_, SnapshotError>(&rows, filter.clone(), None, &mut session, parse).await;
    assert!(
        matches!(result, Err(SnapshotError::Domain(SandboxStoreError::Corrupt(ref message))) if message == "bad child")
    );
    let sent = take(&server);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].get_document("lsid").unwrap(), lsid);
    assert!(!sent[0].contains_key("projection"));

    server.lock().unwrap().find("children", refused());
    let result = read_children::<_, SnapshotError>(&rows, filter, None, &mut session, parse).await;
    assert!(
        matches!(result, Err(SnapshotError::Driver(error)) if error.to_string().contains("refused"))
    );
}
