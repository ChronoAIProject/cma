//! Whether a listing was told as one of an Agent that hands in the values
//! a workspace asks for, as the document of the listing says it.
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

    // Told again without, the listing is on record as told without
    // before the workspace has answered.
    due(&database, "gsh_a", doc! {"due_at":ago(1000)}).await;
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.share_id, a);
    assert_eq!(store.intend(&claimed, &ACTIVE).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(!stored.contains_key("values"));
    assert_eq!(stored.get_str("availability").ok(), Some("active"));
    let read = store.get(&a).await.unwrap().unwrap();
    assert!(!read.told_values && !read.confirmed);

    // So is a share that is set out to be taken back.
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_listing_that_says_the_agent_hands_values_in_is_on_record_before_it_is_told() {
    let (database, store) = migrated().await;
    let a = share("gsh_a");
    store.enroll(&a, WORKSPACE).await.unwrap();
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(store.intend_valued(&claimed, &ACTIVE).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert_eq!(stored.get_bool("values").ok(), Some(true));
    assert_eq!(stored.get_str("availability").ok(), Some("active"));
    assert_eq!(stored.get_bool("confirmed").ok(), Some(false));
    assert!(!stored.contains_key("expire_at"));
    let read = store.get(&a).await.unwrap().unwrap();
    assert!(read.told_values && !read.confirmed);

    // The workspace knows of no such thing. Before it is told without,
    // the record says so.
    assert_eq!(store.intend(&claimed, &ACTIVE).await, Ok(true));
    assert!(!row(&database, "gsh_a")
        .await
        .unwrap()
        .contains_key("values"));
    assert_eq!(store.intend_valued(&claimed, &ACTIVE).await, Ok(true));

    // Confirmed, it stays on record with the listing.
    let confirmed = GuildRegistrationStep::Confirmed {
        agent_ref: "agt_1".into(),
        look_again: None,
    };
    assert_eq!(store.settle(&claimed, &confirmed).await, Ok(true));
    let read = store.get(&a).await.unwrap().unwrap();
    assert!(read.told_values && read.confirmed);
    // A claim that another one came after writes nothing.
    due(&database, "gsh_a", doc! {"due_at":ago(1000)}).await;
    let later = store.claim().await.unwrap().unwrap();
    assert_eq!(store.intend(&claimed, &ACTIVE).await, Ok(false));
    assert_eq!(store.intend_valued(&claimed, &PAUSED).await, Ok(false));
    assert!(store.get(&a).await.unwrap().unwrap().told_values);

    // A share that is taken back hands nothing in, however that is put.
    let withdrawn = GuildTold::Withdrawn;
    assert_eq!(store.intend_valued(&later, &withdrawn).await, Ok(true));
    let stored = row(&database, "gsh_a").await.unwrap();
    assert!(!stored.contains_key("values") && !stored.contains_key("availability"));
    assert!(stored.contains_key("expire_at"));
    database.drop().await.unwrap();
}

/// Which of `ids` are due before `later`, in the order given.
async fn due_before(
    database: &Database,
    ids: &[&'static str],
    later: DateTime,
) -> Vec<&'static str> {
    let mut due = Vec::new();
    for id in ids {
        let row = row(database, id).await.unwrap();
        if row.get_datetime("due_at").unwrap() < &later {
            due.push(*id);
        }
    }
    due
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn listings_whose_record_says_otherwise_of_values_are_made_due_and_no_others() {
    let (database, store) = migrated().await;
    let later = DateTime::from_millis(DateTime::now().timestamp_millis() + 3_600_000);
    // Told without, told with, taken back, never told, and one of each
    // way that is waiting out a failure.
    let listed = doc! {"told":"listed","availability":"active"};
    let valued = doc! {"told":"listed","availability":"active","values":true};
    let failing = |mut row: Document| {
        row.insert("attempts", 2_i64);
        row
    };
    let rows = [
        ("gsh_plain", listed.clone()),
        ("gsh_valued", valued.clone()),
        ("gsh_withdrawn", doc! {"told":"withdrawn"}),
        ("gsh_new", doc! {}),
        ("gsh_plain_failing", failing(listed)),
        ("gsh_valued_failing", failing(valued)),
    ];
    let ids = rows.clone().map(|(id, _)| id);
    for (id, mut set) in rows {
        store.enroll(&share(id), WORKSPACE).await.unwrap();
        set.insert("due_at", later);
        due(&database, id, set).await;
    }
    assert!(due_before(&database, &ids, later).await.is_empty());
    // A replica that lists Agents as handing values in begins.
    store.hasten_unlike(true).await.unwrap();
    assert_eq!(due_before(&database, &ids, later).await, ["gsh_plain"]);
    // One that does not.
    store.hasten_unlike(false).await.unwrap();
    let both = ["gsh_plain", "gsh_valued"];
    assert_eq!(due_before(&database, &ids, later).await, both);
    // A record that was due sooner keeps its time.
    let sooner = row(&database, "gsh_plain").await.unwrap();
    store.hasten_unlike(true).await.unwrap();
    assert_eq!(row(&database, "gsh_plain").await.unwrap(), sooner);
    database.drop().await.unwrap();
}
