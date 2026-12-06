use super::*;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn unclaimed_message_expiry_before_revive_releases_reservation_once() {
    crate::dependency_test_support::on_test_stack(exercise_expiry);
}

async fn exercise_expiry() {
    let (client, name) = database("unclaimed_revive_expiry").await;
    let fixture = Fixture::with_budget(&client, &name, true).await;
    let store = &fixture.store;
    let admitted = &fixture.command;
    assert_eq!(admitted.status, AgentResponseStatus::Queued);
    assert_eq!(fixture.parent.status, SandboxStatus::Paused);
    assert!(fixture.parent.in_flight_operation().is_none());
    let id = &admitted.receipt.envelope.command_id;
    let hold = doc! {"_id": format!("command:{id}")};
    let owner = doc! {"_id": format!("owner:{}", fixture.agent.owner)};
    let read_budget =
        |filter| async move { store.model_budget.find_one(filter).await.unwrap().unwrap() };
    let before = read_budget(hold.clone()).await;
    let mut settled = before.clone();
    let reservation = settled
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("reservation")
        .unwrap();
    assert!(!reservation.get_bool("settled").unwrap());
    let units = u64::try_from(reservation.get_i64("reserved_units").unwrap()).unwrap();
    assert!(units > 0);
    reservation.insert("settled", true);
    let mut expected_owner: layer2_core::budget::OwnerBudget =
        crate::store::sandbox_mongo::read_record(&read_budget(owner.clone()).await).unwrap();
    assert_eq!(expected_owner.reserved, units);
    expected_owner.reserved -= units;

    let expire = || {
        store.reject_unclaimed_command(
            id,
            admitted.revision,
            CommandFailureCode::QueueTimeout,
            admitted.queue_deadline.clone(),
        )
    };
    expire().await.unwrap();
    let failed = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(failed.receipt, admitted.receipt);
    assert_eq!(failed.revision, admitted.revision + 1);
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    let failure = failed.work.failure.as_ref().unwrap();
    assert_eq!(failure.code, CommandFailureCode::QueueTimeout);
    assert_eq!(failure.at, admitted.queue_deadline);
    assert_eq!(read_budget(hold.clone()).await, settled);
    let released_owner = read_budget(owner.clone()).await;
    let observed_owner: layer2_core::budget::OwnerBudget =
        crate::store::sandbox_mongo::read_record(&released_owner).unwrap();
    assert_eq!(observed_owner, expected_owner);

    assert_eq!(expire().await, Err(CommandLedgerError::StaleClaim));
    assert_eq!(store.get_command(id).await.unwrap(), Some(failed));
    assert_eq!(read_budget(hold).await, settled);
    assert_eq!(read_budget(owner).await, released_owner);
    assert_eq!(
        store.get_sandbox(&fixture.parent.id).await.unwrap(),
        Some(fixture.parent)
    );
    client.database(&name).drop().await.unwrap();
}
