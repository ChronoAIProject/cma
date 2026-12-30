//! What a version that lists Agents as handing values in leaves on the
//! document of a listing, read by this version, which tells no listing so
//! and writes no such thing.
use super::*;

async fn due(database: &Database, id: &str, change: Document) {
    rewrite(database, id, doc! {"$set":change}).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_listing_told_as_handing_values_in_is_read_and_loses_that_when_told_again() {
    let (database, store) = migrated().await;
    listed(&store, "gsh_a", WORKSPACE, "agt_1").await;
    listed(&store, "gsh_b", WORKSPACE, "agt_2").await;
    let (a, b) = (share("gsh_a"), share("gsh_b"));
    let read = store.get(&a).await.unwrap().unwrap();
    assert!(!read.told_values);
    assert!(!row(&database, "gsh_a")
        .await
        .unwrap()
        .contains_key("values"));

    // A later version told the workspace so of one, and of the other
    // that it does not.
    due(&database, "gsh_a", doc! {"values":true,"due_at":ago(2000)}).await;
    due(&database, "gsh_b", doc! {"values":false,"due_at":ago(1000)}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, a);
    assert!(claimed.told_values && claimed.confirmed);
    assert_eq!(claimed.told, Some(ACTIVE));
    let other = store.claim().await.unwrap().unwrap();
    assert_eq!(other.share_id, b);
    assert!(!other.told_values && other.confirmed);
    assert!(store.get(&a).await.unwrap().unwrap().told_values);

    // A step that tells nothing leaves it as it is.
    let unchanged = GuildRegistrationStep::Unchanged { look_again: None };
    assert_eq!(store.settle(&claimed, &unchanged).await, Ok(true));
    assert_eq!(store.settle(&other, &unchanged).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_bool("values").ok(), Some(true));
    let stored = row(&database, "gsh_b").await.unwrap();
    assert_eq!(stored.get_bool("values").ok(), Some(false));

    // Told again by this version, the listing is on record as told
    // without it, before the workspace has answered.
    due(&database, "gsh_a", doc! {"due_at":ago(1000)}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, a);
    assert_eq!(store.intend(&claimed, &ACTIVE).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(!stored.contains_key("values"));
    assert_eq!(stored.get_str("availability").ok(), Some("active"));
    let read = store.get(&a).await.unwrap().unwrap();
    assert!(!read.told_values && !read.confirmed);

    // So is a share this version sets out to take back.
    due(&database, "gsh_b", doc! {"values":true,"due_at":ago(1000)}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, b);
    assert!(claimed.told_values);
    assert_eq!(
        store.intend(&claimed, &GuildTold::Withdrawn).await,
        Ok(true)
    );
    let stored = row(&database, "gsh_b").await.unwrap();
    assert!(!stored.contains_key("values"));
    assert_eq!(stored.get_str("told").ok(), Some("withdrawn"));
    database.drop().await.unwrap();
}
