use super::*;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn unclaimed_message_expiry_before_revive_releases_reservation_once() {
    crate::dependency_test_support::on_test_stack(|| async {
        let (client, name) = database("unclaimed_revive_expiry").await;
        exercise_expiry(&client, &name, None).await;
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
fn unclaimed_message_expiry_lost_commit_reply_releases_reservation_once() {
    crate::dependency_test_support::on_test_stack(|| async {
        let (admin, client, name, app_name) = super::commit_outcomes::failpoint_client().await;
        exercise_expiry(&client, &name, Some((&admin, &app_name))).await;
    });
}

async fn exercise_expiry(client: &Client, name: &str, lost_reply: Option<(&Client, &str)>) {
    let fixture = Fixture::with_budget(client, name, true).await;
    let store = &fixture.store;
    let observer_client = lost_reply.map_or(client, |(admin, _)| admin);
    let observer = &MongoSandboxStore::open(observer_client, name)
        .await
        .unwrap();
    let admitted = &fixture.command;
    assert_eq!(admitted.status, AgentResponseStatus::Queued);
    assert_eq!(fixture.parent.status, SandboxStatus::Paused);
    assert!(fixture.parent.in_flight_operation().is_none());
    let id = &admitted.receipt.envelope.command_id;
    let hold = doc! {"_id": format!("command:{id}")};
    let owner = doc! {"_id": format!("owner:{}", fixture.agent.owner)};
    let read_budget = |filter| async move {
        observer
            .model_budget
            .find_one(filter)
            .await
            .unwrap()
            .unwrap()
    };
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

    let expire = async |store: &MongoSandboxStore| {
        store
            .reject_unclaimed_command(
                id,
                admitted.revision,
                CommandFailureCode::QueueTimeout,
                admitted.queue_deadline.clone(),
            )
            .await
    };
    if let Some((admin, app_name)) = lost_reply {
        // Mongo applies the commit before injecting the acknowledgement error.
        // Keep it armed for commit retries so the caller sees the uncertainty.
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": "alwaysOn",
                "data": {
                    "failCommands": ["commitTransaction"],
                    "appName": app_name,
                    "writeConcernError": {
                        "code": 50_i32,
                        "codeName": "MaxTimeMSExpired",
                        "errmsg": "fixture commit acknowledgement unavailable",
                    },
                },
            })
            .await
            .unwrap();
        let result = expire(store).await;
        super::commit_outcomes::disable(admin).await;
        assert_eq!(result, Err(CommandLedgerError::Unavailable));
        crate::store::test_visibility::majority_barrier(admin, name).await;
    } else {
        expire(store).await.unwrap();
    }
    let failed = observer.get_command(id).await.unwrap().unwrap();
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

    assert_eq!(expire(observer).await, Err(CommandLedgerError::StaleClaim));
    assert_eq!(observer.get_command(id).await.unwrap(), Some(failed));
    assert_eq!(
        observer
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    assert_eq!(read_budget(hold).await, settled);
    assert_eq!(read_budget(owner).await, released_owner);
    assert_eq!(
        observer.get_sandbox(&fixture.parent.id).await.unwrap(),
        Some(fixture.parent)
    );
    client.database(name).drop().await.unwrap();
}
