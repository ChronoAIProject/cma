use super::*;

#[tokio::test]
async fn v4_replay_checks_fence_before_cached_receipt() {
    let fixture = Fixture::new().await;
    fixture.bootstrap().await;

    let rotation = |fence, origin, id, generation| {
        json!({
            "t": "rotate_credential",
            "d": fixture.envelope(fence, origin, false, json!({
                "rt_op_id": id,
                "credential": {"value":"fixture-only","custody_generation":generation},
            })),
        })
    };
    const CONTROL: &str = "/runtime/control";
    let first = rotation(1, 1, id(1), 2);
    let saved: ControlResponse = fixture.receipt(CONTROL, &first, None).await;
    let _: ControlResponse = fixture
        .receipt(CONTROL, &rotation(2, 2, id(2), 3), None)
        .await;

    let stale = fixture.post(CONTROL, &first, None).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<Value>().await.unwrap(),
        json!({"code": "stale_fence", "current_fence": 2})
    );

    let replay: ControlResponse = fixture
        .receipt(CONTROL, &rotation(3, 1, id(1), 2), None)
        .await;
    let (ControlResponse::RotateCredential(replay), ControlResponse::RotateCredential(saved)) =
        (replay, saved)
    else {
        panic!("expected credential rotation receipts");
    };
    assert_eq!(replay.authority_fence, 3);
    assert_eq!(replay.receipt, saved.receipt);
    failure(
        fixture.post(CONTROL, &rotation(3, 1, id(1), 4), None).await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_replay_mismatch",
    )
    .await;
}

#[tokio::test]
async fn ownership_takeover_rejects_stale_cached_replay() {
    let mut fixture = Fixture::new().await;
    let prior = owner(1);
    fixture.confirm(&prior).await;
    let first = purge_request(&fixture, 1, 1);
    let saved: PurgeAgentSlotResponse = fixture.receipt(PURGE, &first, Some(&prior)).await;
    let current = owner(2);
    fixture.confirm(&current).await;

    let replay = purge_request(&fixture, 2, 1);
    failure(
        fixture.post(PURGE, &replay, Some(&prior)).await,
        StatusCode::BAD_REQUEST,
        "manager_ownership_stale",
    )
    .await;
    let confirmed: PurgeAgentSlotResponse = fixture.receipt(PURGE, &replay, Some(&current)).await;
    assert_eq!(confirmed.receipt, saved.receipt);
    assert_eq!(confirmed.authority_fence, 2);

    fixture.restart().await;
    failure(
        fixture.post(PURGE, &replay, Some(&current)).await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_identity",
    )
    .await;
    let pinned = purge_request(&fixture, 2, 1);
    failure(
        fixture.post(PURGE, &pinned, Some(&current)).await,
        StatusCode::BAD_REQUEST,
        "manager_ownership_stale",
    )
    .await;
    fixture.confirm(&current).await;
    let confirmed: PurgeAgentSlotResponse = fixture.receipt(PURGE, &pinned, Some(&current)).await;
    assert_eq!(confirmed.receipt, saved.receipt);
    let stale = fixture
        .post(PURGE, &purge_request(&fixture, 1, 1), Some(&current))
        .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
}
