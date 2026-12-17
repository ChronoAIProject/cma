use super::retirement_case6::{seed_accepted_mint, RetirementFixture};
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::SandboxStatus;
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::bson::DateTime;
use std::time::Duration;

pub(super) async fn exercise_retirement_credential_groups() {
    for final_error in [
        AttemptError::ProofUnavailable,
        AttemptError::ReauthorizationRequired,
    ] {
        exercise_credential_refusal(final_error).await;
    }
}

async fn exercise_credential_refusal(last_error: AttemptError) {
    let fixture = RetirementFixture::open("retained_credential").await;
    seed_accepted_mint(
        &fixture.database,
        &fixture.parent,
        "mint_00000000-0000-4000-8000-000000000038",
    )
    .await;
    let receipt = fixture.seal().await;
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let sealed = fixture.snapshot().await;
    assert!(sealed.parent.get_bool("owner_slot_released").unwrap());
    assert_eq!(sealed.debts.len(), 2);
    let retention = Duration::from_secs(60);
    let now = DateTime::now().timestamp_millis();
    let writer = fixture.store.outbox_debts();
    let buckets = [sandbox_shard_id(receipt.sandbox_id.as_str())];
    let candidates = writer.due_in(&buckets, now, 8).await.unwrap();
    let credential = candidates
        .iter()
        .find(|candidate| candidate.kind == CompensationDebtKind::CredentialRevoke)
        .unwrap();
    assert!(matches!(&credential.payload, DebtPayload::Credentials(targets) if targets.len() == 1));
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(credential, "fixture-issuer-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the exact retained mint must be claimable");
    };
    assert_eq!(
        writer
            .finish_claim(&claim, AttemptResult::DeadLetter { error: last_error }, now)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::DeadLetter)
    );
    let completed = fixture.snapshot().await;
    assert_eq!(completed.parent, sealed.parent);
    assert_eq!(completed.hierarchy, sealed.hierarchy);
    assert_eq!(completed.quota, sealed.quota);
    let credential_row = completed
        .debts
        .iter()
        .find(|row| row.get_str("_id").unwrap() == credential.debt_key)
        .unwrap();
    assert_eq!(credential_row.get_str("status").unwrap(), "dead_letter");
    let fresh = MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
        .await
        .unwrap();
    assert_eq!(
        fresh
            .seal_retirement(&fixture.request("fixture-replacement-manager"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    assert_eq!(
        fresh
            .publish_retirement(&target, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let retiring = fresh
        .get_sandbox(&receipt.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert_eq!(retiring.runtime, fixture.parent.runtime);
    assert_eq!(retiring.lifecycle.home, fixture.parent.lifecycle.home);
    assert!(retiring.purge_after.is_none());
    assert_eq!(fixture.snapshot().await, completed);
    fixture.database.drop().await.unwrap();
}
