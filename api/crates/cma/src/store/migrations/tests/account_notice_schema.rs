use super::*;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn account_notice_schema_is_an_explicit_resumable_step() {
    let (client, database, _) = fixture().await;
    let step = Step::AccountNotices;
    let ledger = ledger::Ledger::for_step(client, database.clone(), step);
    let pending = step.inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 3);
    assert!(database.list_collection_names().await.unwrap().is_empty());
    assert!(pending
        .iter()
        .all(|(name, _)| *name == "account_disable_notices"));
    // Erasure pages notices by their person, so that index comes first.
    let key = pending[0].1.get_document("key").unwrap();
    assert_eq!(key, &doc! {"subject":1,"_id":1});

    // One index is created, then the executor is lost before completion.
    let (collection, index) = pending.into_iter().next().unwrap();
    ledger.initialize().await.unwrap();
    ledger.claim(&identity()).await.unwrap();
    assert!(step.create(&database, collection, index).await.unwrap());
    expire(&database).await;
    assert_eq!(
        apply_indexes(&ledger, &database, &identity())
            .await
            .unwrap()["outcome"],
        "completed"
    );
    assert_eq!(
        apply_indexes(&ledger, &database, &identity())
            .await
            .unwrap()["outcome"],
        "already_completed"
    );
    assert!(step.inspect(&database).await.unwrap().is_empty());
    let rows = database.collection::<Document>(collection);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);

    // Each notice is removed at its own deadline: the index expires a
    // document the moment its date has passed.
    let indexes = database
        .run_command(doc! {"listIndexes": collection})
        .await
        .unwrap();
    let listed = indexes.get_document("cursor").unwrap();
    let listed = listed.get_array("firstBatch").unwrap();
    let named = |name: &str| {
        listed
            .iter()
            .filter_map(|index| index.as_document())
            .find(|index| index.get_str("name").ok() == Some(name))
            .unwrap()
    };
    let expiry = named("account_disable_notice_expiry");
    assert_eq!(expiry.get_document("key").unwrap(), &doc! {"expire_at":1});
    let after = expiry.get("expireAfterSeconds").unwrap();
    assert_eq!(after.as_i32().map(i64::from).or(after.as_i64()), Some(0));
    let due = named("account_disable_notice_due");
    let key = doc! {"state":1,"due_at":1,"_id":1};
    assert_eq!(due.get_document("key").unwrap(), &key);

    // This step leaves the launch collections alone: beside its own
    // collection there is only the ledger of the steps themselves.
    let mut created = database.list_collection_names().await.unwrap();
    created.sort_unstable();
    assert_eq!(created, ["account_disable_notices", ledger::COLLECTION]);
    let marks = Step::GuildLaunchMarks.inspect(&database).await.unwrap();
    assert_eq!(marks.len(), 2);

    database
        .run_command(doc! {
            "createIndexes": collection,
            "indexes": [{"name": "unexpected", "key": {"received_at": 1}}],
        })
        .await
        .unwrap();
    assert!(step.inspect(&database).await.is_err());
    database.drop().await.unwrap();
}
