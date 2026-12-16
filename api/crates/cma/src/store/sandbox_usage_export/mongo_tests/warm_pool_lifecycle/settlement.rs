use super::{retirement, MongoSandboxStore, RetireTarget, Sandbox};
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};

pub(super) async fn settle_home(store: &MongoSandboxStore, parent: &Sandbox, disk_seconds: u64) {
    let original = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_deref()
        .unwrap();
    let stop_ms = retirement(parent).now_ms;
    let outbox = store.outbox_debts();
    let bucket = layer2_core::sandbox_shard_id(parent.id.as_str());
    let now_ms = outbox.server_time_ms().await.unwrap();
    let pending = outbox.due_in(&[bucket], now_ms, 20).await.unwrap();
    let debt = pending
        .iter()
        .find(|debt| matches!(debt.payload, DebtPayload::Home(_)))
        .unwrap();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "fixture-home-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected original Home debt");
    };
    if disk_seconds > 25 {
        let disk_stop_ms = stop_ms + i64::try_from(disk_seconds - 25).unwrap() * 1000;
        assert!(outbox
            .retain_retirement_usage_observation(&claim, original, disk_stop_ms, false, true)
            .await
            .unwrap());
    }
    assert!(outbox
        .retain_retirement_usage_observation(&claim, original, stop_ms, true, true)
        .await
        .unwrap());
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-home-finality".into()
                },
                stop_ms + 20_000
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Settled),
    );
    assert!(!outbox
        .retain_retirement_usage_observation(&claim, original, stop_ms + 35_000, true, true)
        .await
        .unwrap());
}

pub(super) async fn settle_credential(
    store: &MongoSandboxStore,
    target: &RetireTarget<'_>,
    publication_time: i64,
) {
    let outbox = store.outbox_debts();
    let bucket = layer2_core::sandbox_shard_id(target.sandbox_id.as_str());
    let now_ms = outbox.server_time_ms().await.unwrap();
    let pending = outbox.due_in(&[bucket], now_ms, 20).await.unwrap();
    let debt = pending
        .iter()
        .find(|debt| {
            matches!(debt.payload, DebtPayload::Credentials(_))
                && debt.origin.as_ref().is_some_and(|origin| {
                    &origin.sandbox_id == target.sandbox_id
                        && &origin.owner_id == target.owner
                        && origin.op_id == target.op_id
                })
        })
        .expect("expected the retirement credential debt");
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "fixture-credential-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected to claim the retirement credential debt");
    };
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-credential-revocation".into(),
                },
                publication_time,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Settled),
    );
}
