use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn funding_admission_fences_stale_writers_and_commits_the_receipt_once() {
    let (client, name) = database("command_funding_attempt").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let request = request(&agent, &parent, "funded-command");
    let competing_store = MongoSandboxStore::open(&client, &name).await.unwrap();

    let BeginFundingAdmission::Started(first) =
        store.begin_funding_admission(&request).await.unwrap()
    else {
        panic!("expected a funding attempt");
    };
    assert!(matches!(
        competing_store
            .begin_funding_admission(&request)
            .await
            .unwrap(),
        BeginFundingAdmission::Pending
    ));
    assert!(matches!(
        competing_store.reserve_command(request.clone()).await,
        Err(CommandLedgerError::Unavailable)
    ));
    assert!(store
        .get_admitted_command(&request.scope(), &request.key_sha256)
        .await
        .unwrap()
        .is_none());

    store
        .refuse_funding_admission(&request, &first, FundingRefusalReason::Insufficient)
        .await
        .unwrap();
    let BeginFundingAdmission::Started(second) = competing_store
        .begin_funding_admission(&request)
        .await
        .unwrap()
    else {
        panic!("expected a new revision after confirmed refusal");
    };
    assert!(matches!(
        store.reserve_funded_command(request.clone(), &first).await,
        Err(CommandLedgerError::Unavailable)
    ));
    assert!(matches!(
        store
            .refuse_funding_admission(&request, &first, FundingRefusalReason::Unavailable)
            .await,
        Err(CommandLedgerError::Unavailable)
    ));
    let accepted = record(
        competing_store
            .reserve_funded_command(request.clone(), &second)
            .await
            .unwrap(),
    );
    let BeginFundingAdmission::Existing(recovered) =
        store.begin_funding_admission(&request).await.unwrap()
    else {
        panic!("expected the durable receipt");
    };
    assert_eq!(accepted.receipt, recovered.receipt);
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn funding_admission_recovers_expired_writer_and_serializes_concurrent_reservations() {
    let (client, name) = database("funding_admission_race").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let request = request(&agent, &parent, "crashed-attempt");
    let other = MongoSandboxStore::open(&client, &name).await.unwrap();
    let BeginFundingAdmission::Started(first) =
        store.begin_funding_admission(&request).await.unwrap()
    else {
        panic!("expected a pending writer");
    };
    // A crash leaves a durable lease but no command. Expiration permits
    // ownership recovery, without claiming the original reserve did not run.
    store.agent_command_funding_attempts.update_one(
        doc! {"_id": FundingAdmissionAttempt::key(&request)},
        doc! {"$set": {"attempt.lease_until": mongodb::bson::serialize_to_bson(&std::time::UNIX_EPOCH).unwrap()}},
    ).await.unwrap();
    let (left, right) = tokio::join!(
        store.begin_funding_admission(&request),
        other.begin_funding_admission(&request),
    );
    let mut winners = [left, right].into_iter().filter_map(|result| match result {
        Ok(BeginFundingAdmission::Started(attempt)) => Some(attempt),
        Ok(BeginFundingAdmission::Pending) | Err(CommandLedgerError::Unavailable) => None,
        _ => panic!("unexpected attempt outcome"),
    });
    let winner = winners
        .next()
        .expect("exactly one successor owns the attempt");
    assert!(winners.next().is_none());
    assert!(matches!(
        store.reserve_funded_command(request.clone(), &first).await,
        Err(CommandLedgerError::Unavailable)
    ));
    let (left, right) = tokio::join!(
        store.reserve_funded_command(request.clone(), &winner),
        other.reserve_funded_command(request.clone(), &winner),
    );
    let accepted: Vec<_> = [left, right]
        .into_iter()
        .filter_map(|result| result.ok().map(record))
        .collect();
    assert!(!accepted.is_empty());
    assert!(accepted
        .iter()
        .all(|row| row.receipt == accepted[0].receipt));
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    assert_eq!(
        store
            .get_admitted_command(&request.scope(), &request.key_sha256)
            .await
            .unwrap()
            .unwrap()
            .receipt,
        accepted[0].receipt
    );
    client.database(&name).drop().await.unwrap();
}
