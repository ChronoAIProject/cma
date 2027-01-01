use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn short_effect_delete_aborts_before_deleting_the_member_or_committing() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("Mongo replica-set URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "cma_short_erasure_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let collections = Collections::from_database(&database);
    let member_id = "synthetic-member";
    let effect_id = "synthetic-effect";
    collections
        .members
        .insert_one(doc! {"_id":member_id})
        .await
        .unwrap();
    collections
        .effects
        .insert_one(doc! {"_id":effect_id,"registration":member_id})
        .await
        .unwrap();

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let empty = BTreeSet::new();
    let scope = Scope {
        subject: "synthetic-owner",
        sandboxes: &empty,
        organization_sandboxes: &empty,
    };
    let removal = Removal {
        collections: &collections,
        scope: &scope,
    };
    let mut deleted = Deleted::new();
    let result = removal
        .remove_members(vec![member_id.to_owned()], 2, &mut deleted, &mut session)
        .await
        .map(|()| deleted);
    let member_before_abort = find_row(&collections.members, member_id, &mut session)
        .await
        .unwrap();
    let result = finish_removal(&mut session, result).await;
    let commit = session.commit_guarded().await;
    let stored_effect = collections
        .effects
        .find_one(doc! {"_id":effect_id})
        .await
        .unwrap();
    database.drop().await.unwrap();

    assert!(matches!(result, Err(EraseError::Corrupt)), "{result:?}");
    assert!(member_before_abort.is_some());
    assert!(commit.is_err());
    assert!(stored_effect.is_some());
}
