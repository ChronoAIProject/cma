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
async fn credential_rotations_keep_their_own_fence_below_sandbox_operations() {
    let fixture = Fixture::new().await;
    let bootstrapped = fixture.bootstrap().await;
    assert_eq!(bootstrapped.authority_fence, 1);

    // Each active rotation uses its custody generation as fence and origin.
    let rotation = |generation: u64| {
        json!({
            "t": "rotate_credential",
            "d": fixture.envelope(generation, generation, false, json!({
                "rt_op_id": id(generation),
                "credential": {"value":"fixture-only","custody_generation":generation},
            })),
        })
    };
    const CONTROL: &str = "/runtime/control";
    for generation in [2, 3] {
        let response: ControlResponse = fixture.receipt(CONTROL, &rotation(generation), None).await;
        let ControlResponse::RotateCredential(rotated) = response else {
            panic!("expected a credential rotation receipt");
        };
        assert_eq!(rotated.authority_fence, generation);
        assert!(rotated.receipt.installed);
    }
    let stale = fixture.post(CONTROL, &rotation(2), None).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<Value>().await.unwrap(),
        json!({"code": "stale_fence", "current_fence": 3})
    );

    // A later major operation at fence 2 is not fenced by credential rotations.
    let replay = fixture.envelope(
        2,
        1,
        false,
        json!({
            "rt_op_id": id(10), "credential": credential(), "install": commands(),
            "default_workspace": {
                "workspace_id": "default-workspace", "name": "default-project",
                "source": {"type":"init"}, "clone_depth": 1
            }
        }),
    );
    let replayed: BootstrapRuntimeResponse =
        fixture.receipt(BOOTSTRAP_RUNTIME_PATH, &replay, None).await;
    assert_eq!(replayed.authority_fence, 2);
    assert_eq!(replayed.receipt, bootstrapped.receipt);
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
