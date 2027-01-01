use cma_usage::shared_child_capacity_rules::{
    child_capacity_read, child_capacity_retained, ChildCapacityRead,
};

#[test]
fn only_over_limit_skips_the_legacy_read() {
    assert!(matches!(
        child_capacity_read(0),
        ChildCapacityRead::LegacyReservation
    ));
    assert!(matches!(
        child_capacity_read(16),
        ChildCapacityRead::LegacyReservation
    ));
    assert!(matches!(
        child_capacity_read(17),
        ChildCapacityRead::Count(17)
    ));
}

#[test]
fn a_retained_reservation_refuses_the_count() {
    assert_eq!(child_capacity_retained(0, false), Ok(0));
    assert_eq!(child_capacity_retained(16, false), Ok(16));
    assert_eq!(child_capacity_retained(0, true), Err(()));
    assert_eq!(child_capacity_retained(16, true), Err(()));
}

#[cfg(feature = "reporting")]
#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn child_count_and_legacy_lookup_share_the_supplied_transaction() {
    use cma_usage::shared_child_capacity::{count_children, ChildCapacityError};
    use mongodb::{
        bson::{doc, Document},
        Client,
    };

    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("usage_child_capacity_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    database.create_collection("children").await.unwrap();
    database.create_collection("legacy").await.unwrap();
    let children = database.collection::<Document>("children");
    let legacy = database.collection::<Document>("legacy");
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();

    children
        .insert_many((0..17).map(|id| doc! {"_id": id, "slot": id % 16}))
        .session(&mut session)
        .await
        .unwrap();
    let decode = |row: &Document| row.get_i32("slot");
    let filter = doc! {"parent": "fixture"};
    let available = count_children(
        &children,
        doc! {},
        &legacy,
        filter.clone(),
        decode,
        &mut session,
    )
    .await;
    assert!(matches!(available, Ok(16)));

    legacy
        .insert_one(doc! {"parent": "fixture"})
        .session(&mut session)
        .await
        .unwrap();
    let retained = count_children(
        &children,
        doc! {},
        &legacy,
        filter.clone(),
        decode,
        &mut session,
    )
    .await;
    assert!(matches!(
        retained,
        Err(ChildCapacityError::RetainedReservation)
    ));

    children
        .update_one(doc! {"_id": 16}, doc! {"$set": {"slot": 16}})
        .session(&mut session)
        .await
        .unwrap();
    let full = count_children(&children, doc! {}, &legacy, filter, decode, &mut session).await;
    assert!(matches!(full, Ok(17)));

    session.abort_transaction().await.unwrap();
    database.drop().await.unwrap();
}
