use super::*;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn guild_launch_schema_is_an_explicit_resumable_step() {
    let (client, database, _) = fixture().await;
    let step = Step::GuildLaunch;
    let ledger = ledger::Ledger::for_step(client, database.clone(), step);
    let pending = step.inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 11);
    assert!(database.list_collection_names().await.unwrap().is_empty());
    // Erasure pages grants and uses by owner, so that index comes first.
    for collection in ["guild_launch_grants", "guild_launch_uses"] {
        let first = pending.iter().find(|(name, _)| *name == collection);
        let key = first.unwrap().1.get_document("key").unwrap();
        assert_eq!(key, &doc! {"owner":1,"_id":1}, "{collection}");
    }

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
    let mut created = database.list_collection_names().await.unwrap();
    created.retain(|name| name.starts_with("guild_"));
    created.sort();
    assert_eq!(
        created,
        [
            "guild_archive_todos",
            "guild_launch_grants",
            "guild_launch_uses"
        ]
    );

    // A share holds one active grant, and a request key makes one grant.
    let grants = database.collection::<Document>("guild_launch_grants");
    let grant = |id: &str, share: &str, state: &str, key: &str| {
        doc! {"_id":id,"owner":"owner-a","share_id":share,"state":state,"key_sha256":key}
    };
    grants
        .insert_one(grant("ggr_one", "gsh_a", "active", "k1"))
        .await
        .unwrap();
    assert!(grants
        .insert_one(grant("ggr_two", "gsh_a", "active", "k2"))
        .await
        .is_err());
    assert!(grants
        .insert_one(grant("ggr_two", "gsh_a", "ended", "k1"))
        .await
        .is_err());
    grants
        .insert_one(grant("ggr_two", "gsh_a", "ended", "k2"))
        .await
        .unwrap();
    grants
        .insert_one(grant("ggr_three", "gsh_b", "active", "k1"))
        .await
        .unwrap();

    // A share has one unsettled use, and a run key is used once per share.
    let uses = database.collection::<Document>("guild_launch_uses");
    let used = |id: &str, share: &str, key: &str, open: bool| {
        doc! {"_id":id,"owner":"owner-a","grant_id":"ggr_one","share_id":share,
        "use_key":key,"open":open}
    };
    uses.insert_one(used("glu_one", "gsh_a", "run-1", true))
        .await
        .unwrap();
    assert!(uses
        .insert_one(used("glu_two", "gsh_a", "run-2", true))
        .await
        .is_err());
    assert!(uses
        .insert_one(used("glu_two", "gsh_a", "run-1", false))
        .await
        .is_err());
    uses.insert_one(used("glu_two", "gsh_a", "run-2", false))
        .await
        .unwrap();
    uses.insert_one(used("glu_three", "gsh_b", "run-1", true))
        .await
        .unwrap();

    database
        .run_command(doc! {
            "createIndexes": "guild_archive_todos",
            "indexes": [{"name": "unexpected", "key": {"share_id": 1}}],
        })
        .await
        .unwrap();
    assert!(step.inspect(&database).await.is_err());
    database.drop().await.unwrap();
}
