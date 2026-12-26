use super::*;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn guild_run_schema_is_an_explicit_resumable_step() {
    let (client, database, _) = fixture().await;
    let step = Step::GuildRuns;
    let ledger = ledger::Ledger::for_step(client, database.clone(), step);
    let pending = step.inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 3);
    assert!(database.list_collection_names().await.unwrap().is_empty());
    assert!(pending
        .iter()
        .all(|(collection, _)| *collection == "guild_runs"));

    // The executor is lost after it claimed the step and before it made
    // anything. Another one completes it.
    ledger.initialize().await.unwrap();
    ledger.claim(&identity()).await.unwrap();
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
    let rows = database.collection::<Document>("guild_runs");
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);

    // The next record to work on is found by when it is due, and the one
    // a workspace speaks of by the workspace's id for the work. Every
    // record is removed at its deadline.
    let indexes = database
        .run_command(doc! {"listIndexes": "guild_runs"})
        .await
        .unwrap();
    let listed = indexes.get_document("cursor").unwrap();
    let listed = listed.get_array("firstBatch").unwrap();
    let names: Vec<&str> = listed
        .iter()
        .filter_map(|index| index.as_document()?.get_str("name").ok())
        .collect();
    assert_eq!(
        names,
        [
            "_id_",
            "guild_run_due",
            "guild_run_by_id",
            "guild_run_expiry"
        ]
    );
    let due = listed[1].as_document().unwrap();
    assert_eq!(due.get_document("key").unwrap(), &doc! {"due_at":1});
    let by_id = listed[2].as_document().unwrap();
    assert_eq!(by_id.get_document("key").unwrap(), &doc! {"run_id":1});
    for index in [due, by_id] {
        assert!(!index.contains_key("expireAfterSeconds") && !index.contains_key("unique"));
    }
    let expiry = listed[3].as_document().unwrap();
    assert_eq!(expiry.get_document("key").unwrap(), &doc! {"expire_at":1});
    let after = expiry.get("expireAfterSeconds").unwrap();
    assert_eq!(after.as_i32().map(i64::from).or(after.as_i64()), Some(0));

    // This step leaves every other collection alone: beside its own there
    // is only the ledger of the steps themselves.
    let mut created = database.list_collection_names().await.unwrap();
    created.sort_unstable();
    assert_eq!(created, [ledger::COLLECTION, "guild_runs"]);
    let registrations = Step::GuildRegistrations.inspect(&database).await.unwrap();
    assert_eq!(registrations.len(), 2);

    database
        .run_command(doc! {
            "createIndexes": "guild_runs",
            "indexes": [{"name": "unexpected", "key": {"phase": 1}}],
        })
        .await
        .unwrap();
    assert!(step.inspect(&database).await.is_err());
    database.drop().await.unwrap();
}
