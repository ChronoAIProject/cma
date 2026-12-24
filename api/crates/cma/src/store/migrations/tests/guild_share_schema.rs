use super::*;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn guild_share_schema_is_an_explicit_resumable_step() {
    let (client, database, _) = fixture().await;
    let step = Step::GuildShares;
    let ledger = ledger::Ledger::for_step(client, database.clone(), step);
    let pending = step.inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 2);
    assert!(database.list_collection_names().await.unwrap().is_empty());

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

    // The lineage index lets an Agent appear in one share per workspace.
    let row = |id: &str, lineage: &[&str]| {
        doc! {"_id":id,"owner":"owner-a","guild_workspace_id":"gws_alpha",
        "agent_lineage":lineage.to_vec()}
    };
    rows.insert_one(row("gsh_one", &["agt_a", "agt_b"]))
        .await
        .unwrap();
    assert!(rows.insert_one(row("gsh_two", &["agt_b"])).await.is_err());
    rows.insert_one(row("gsh_two", &["agt_c"])).await.unwrap();

    database
        .run_command(doc! {
            "createIndexes": collection,
            "indexes": [{"name": "unexpected", "key": {"state": 1}}],
        })
        .await
        .unwrap();
    assert!(step.inspect(&database).await.is_err());
    database.drop().await.unwrap();
}
