use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::preclose::mongo::SealedFixture;
use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::support::seed_accepted_mint;
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::bson::DateTime;
use std::time::Duration;

pub(super) async fn exercise_credential_hold() {
    let fixture = SealedFixture::open("credential_hold").await;
    seed_accepted_mint(
        &fixture.database,
        &fixture.parent,
        "mint_00000000-0000-4000-8000-000000000035",
    )
    .await;
    let receipt = fixture.seal().await;
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let committed = fixture.snapshot().await;
    assert!(committed.parent.get_bool("owner_slot_released").unwrap());
    let outbox = fixture.store.outbox_debts();
    let now = DateTime::now().timestamp_millis();
    let candidates = outbox
        .due_in(&[sandbox_shard_id(receipt.sandbox_id.as_str())], now, 8)
        .await
        .unwrap();
    assert_eq!(candidates.len(), 2);
    let home = candidates
        .iter()
        .find(|candidate| candidate.kind == CompensationDebtKind::HomeStorageRelease)
        .unwrap();
    let credential = candidates
        .iter()
        .find(|candidate| candidate.kind == CompensationDebtKind::CredentialRevoke)
        .unwrap();
    assert!(matches!(&credential.payload, DebtPayload::Credentials(targets) if targets.len() == 1));
    let retention = Duration::from_secs(60);
    for (index, candidate) in [home, credential].into_iter().enumerate() {
        assert_eq!(
            fixture
                .store
                .publish_retirement(&target, now, retention)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert_eq!(
            fixture.snapshot().await.parent,
            committed.parent,
            "pending group {index} must retain the parent"
        );
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(candidate, "fixture-credential-worker", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("the original obligation must be claimable");
        };
        assert_eq!(
            outbox
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: format!("fixture-confirmed-{}", candidate.kind.as_str())
                    },
                    now
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
    }
    assert!(matches!(
        fixture
            .store
            .publish_retirement(&target, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let paid = fixture.snapshot().await;
    assert_eq!(paid.quota, committed.quota);
    assert_eq!(paid.hierarchy, committed.hierarchy);
    fixture.database.drop().await.unwrap();
}
