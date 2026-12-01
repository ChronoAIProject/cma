use super::preclose::mongo::SealedFixture;
use super::*;
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, WriteDisposition};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::bson::DateTime;
use serde_json::json;
use std::sync::atomic::AtomicUsize;

#[path = "../binding_authority_api.rs"]
mod api;
mod credential_hold;
#[path = "../binding_authority_fixture.rs"]
mod fixture;
#[path = "../binding_authority_transport.rs"]
mod transport;

pub(super) async fn exercise_refused_finality() {
    for refusal in [Refusal::ReplacedMember, Refusal::LostDeleteReply] {
        Box::pin(exercise_provider(refusal)).await;
    }
    Box::pin(credential_hold::exercise_credential_hold()).await;
}

#[derive(Clone, Copy)]
enum Refusal {
    ReplacedMember,
    LostDeleteReply,
}

async fn exercise_provider(refusal: Refusal) {
    let fixture = SealedFixture::open("provider_finality").await;
    let mut parent = fixture.parent.clone();
    let native = fixture::NativeFixture::new(&mut parent).await;
    let attachment = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    parent.revision += 1;
    fixture
        .store
        .save_sandbox(fixture.parent.revision, parent.clone())
        .await
        .unwrap();
    let before = native.api.state.lock().unwrap().calls.len();
    let before_runtime = native.transport.responses.load(Ordering::SeqCst);
    let receipt = fixture.seal().await;
    assert_eq!(native.api.state.lock().unwrap().calls.len(), before);
    assert_eq!(
        native.transport.responses.load(Ordering::SeqCst),
        before_runtime
    );
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let sealed = fixture.snapshot().await;
    let retention = Duration::from_secs(60);
    let now = DateTime::now().timestamp_millis();
    assert_eq!(
        fixture
            .store
            .publish_retirement(&target, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let outbox = fixture.store.outbox_debts();
    let debts = outbox
        .due_in(&[sandbox_shard_id(receipt.sandbox_id.as_str())], now, 2)
        .await
        .unwrap();
    let [home] = debts.as_slice() else {
        panic!("one original native home");
    };
    assert_eq!(home.kind, CompensationDebtKind::HomeStorageRelease);
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(home, "fixture-home-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("fixture home must be claimable");
    };
    let effect = home.effect_key("release", &home.debt_key).unwrap();
    let run = || {
        crate::sandbox::home::settle_retiring_native_home(
            native.adapter.as_ref(),
            &parent.id,
            &attachment,
            &effect,
        )
    };
    let before_delete = |state: &api::ApiState| {
        state
            .calls
            .iter()
            .skip(before)
            .filter_map(|(method, path)| (method == "DELETE").then_some(path.clone()))
            .collect::<Vec<_>>()
    };
    match refusal {
        Refusal::ReplacedMember => {
            let mut state = native.api.state.lock().unwrap();
            state.rows.get_mut(api::MEMBER).unwrap()["metadata"]["uid"] =
                json!("fixture-replacement");
        }
        Refusal::LostDeleteReply => native.api.state.lock().unwrap().lose_member_delete = true,
    }
    assert!(run().await.is_err());
    match refusal {
        Refusal::ReplacedMember => {
            let mut state = native.api.state.lock().unwrap();
            assert!(before_delete(&state).is_empty());
            assert!(state.rows.contains_key(api::POD));
            assert!(state.rows.contains_key(api::VOLUME));
            let original = &attachment
                .receipt
                .native_authority
                .as_ref()
                .unwrap()
                .sandbox_uid;
            state.rows.get_mut(api::MEMBER).unwrap()["metadata"]["uid"] = json!(original);
        }
        Refusal::LostDeleteReply => {
            let state = native.api.state.lock().unwrap();
            assert_eq!(
                before_delete(&state),
                [native.claim_path.clone(), api::MEMBER.into()]
            );
        }
    }
    assert_eq!(
        fixture
            .store
            .publish_retirement(&target, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(fixture.snapshot().await.parent, sealed.parent);
    let evidence = run().await.unwrap();
    {
        let state = native.api.state.lock().unwrap();
        assert_eq!(
            before_delete(&state),
            [native.claim_path.clone(), api::MEMBER.into()]
        );
        for path in [
            native.claim_path.as_str(),
            api::MEMBER,
            api::POD,
            api::VOLUME,
        ] {
            assert!(!state.rows.contains_key(path));
        }
    }
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: evidence
                },
                DateTime::now().timestamp_millis()
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let published = fixture
        .store
        .publish_retirement(&target, DateTime::now().timestamp_millis(), retention)
        .await
        .unwrap();
    let RetirementPublication::Retired { purge_after } = published else {
        panic!("exact provider absence must allow retirement");
    };
    assert_eq!(
        fixture
            .store
            .seal_retirement(&fixture.request("fixture-fresh-manager"))
            .await
            .unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after
        }
    );
    assert_eq!(fixture.snapshot().await.hierarchy, sealed.hierarchy);
    assert_eq!(
        native.transport.responses.load(Ordering::SeqCst),
        before_runtime
    );
    fixture.database.drop().await.unwrap();
}
