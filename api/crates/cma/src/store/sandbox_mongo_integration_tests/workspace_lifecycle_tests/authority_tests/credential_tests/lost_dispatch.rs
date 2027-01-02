use super::*;
use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
use crate::sandbox::worker::fenced_timeout::{PhaseBError, RollbackCause, TimeoutPersistence as _};
use crate::sandbox::worker::native_create::{create_issuance_refusal, settle_create_credential};
use crate::store::LostIssuance;
use layer2_core::sandbox::lifecycle::OpExecPhase;

async fn rule(fixture: &Fixture, lost: LostIssuance) -> Confirmed<RollbackCause> {
    fixture
        .store
        .sandbox_phases("provisioning")
        .mark_lost_create_issuance_rollback(fixture.operation.as_ref().unwrap(), lost)
        .await
        .unwrap()
}

async fn phase(fixture: &Fixture) -> OpExecPhase {
    fixture
        .store
        .read_admitted_sandbox_operation(
            &fixture.claim.id,
            layer2_core::sandbox_shard_id(fixture.claim.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap()
        .lease
        .phase
}

/// One POST leaves the holder, its result never arrives, and the attempt is dropped.
async fn drop_dispatch(fixture: &mut Fixture) -> crate::sandbox::CredentialIssuance {
    let original = fixture.issue(1);
    fixture.prepare().await.stall_body();
    original.abort();
    assert!(original.await.unwrap_err().is_cancelled());
    let intent = fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(intent.state, crate::sandbox::IssuanceState::Unknown);
    intent
}

fn late_result(
    fixture: &Fixture,
    intent: &crate::sandbox::CredentialIssuance,
) -> CredentialMaterial {
    CredentialMaterial {
        source: fixture.claim.credential.source.clone(),
        github_route: None,
        sandbox_id: fixture.claim.id.clone(),
        owner: fixture.claim.owner.clone(),
        authority: layer2_core::sandbox::SandboxCredentialAuthority {
            generation: intent.generation,
            provider_key_id: "fixture-provider-key".into(),
            provider_state_version: 7,
            issued_at: intent.created_at.clone(),
            expires_at: at(3600),
            grant_fingerprint: "a".repeat(64),
        },
        value: SecretValue::new(format!("fixture_{}", uuid::Uuid::new_v4())),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn short_create_grant_leaves_the_only_dispatch_for_renewal() {
    let mut fixture = Fixture::new("mint_short_lease").await;
    let rows = fixture
        .client
        .database(&fixture.name)
        .collection::<mongodb::bson::Document>("sandboxes");
    let id = fixture.claim.id.clone();
    let set_remaining = |ms: i64| {
        rows.update_one(
            mongodb::bson::doc! {"_id": id.as_str()},
            vec![mongodb::bson::doc! {"$set": {
                "op_lease.lease_until_ms": {"$add": [{"$toLong":"$$NOW"}, ms]},
            }}],
        )
    };
    set_remaining(1_300).await.unwrap();
    let issued = fixture.issue(1);
    super::acknowledgements::prepare_only(&mut fixture).await;
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), issued)
        .await
        .expect("the mint POST must not be sent")
        .unwrap()
        .unwrap();
    assert!(matches!(result, Err(CredentialError::Uncertain)));
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 0);
    assert!(fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .is_none());
    assert_eq!(phase(&fixture).await, OpExecPhase::Executing);
    set_remaining(5_000).await.unwrap();
    let issued = fixture.issue(1);
    accepted(fixture.prepare().await);
    issued.await.unwrap().unwrap().unwrap();
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn same_holder_dispatch_without_a_result_ends_the_create_at_once() {
    let mut fixture = Fixture::new("mint_lost_same_holder").await;
    let operation = fixture.operation.clone().unwrap();
    // Nothing is reserved yet: the Create keeps executing.
    assert_eq!(
        rule(&fixture, LostIssuance::Settled).await,
        Confirmed::Superseded
    );
    let intent = drop_dispatch(&mut fixture).await;
    // The same holder runs the operation again under the same fence. No
    // takeover happened, so claim qualification never rules on this Create.
    assert_eq!(
        operation.lease.op_fence,
        operation.lease.originating_fence()
    );
    assert!(matches!(
        fixture.issue(1).await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    assert_eq!(phase(&fixture).await, OpExecPhase::Executing);
    // An attempt that lost custody beside the dispatch rules on nothing.
    assert!(matches!(
        settle_create_credential(
            &fixture.store,
            &operation,
            Err::<(), _>(PhaseBError::CustodyLost),
            Ok(Err(CredentialError::Uncertain)),
        )
        .await,
        Err(PhaseBError::CustodyLost)
    ));
    assert_eq!(phase(&fixture).await, OpExecPhase::Executing);
    // With custody the ruling ends the Create, whatever else that step reports.
    assert!(matches!(
        settle_create_credential(
            &fixture.store,
            &operation,
            Err::<(), _>(PhaseBError::RetryAfter(std::time::Duration::ZERO)),
            Ok(Err(CredentialError::Uncertain)),
        )
        .await,
        Err(PhaseBError::Fatal)
    ));
    assert_eq!(phase(&fixture).await, OpExecPhase::FencingRollback);
    // The worker's own marker write reads the same decision back.
    assert_eq!(
        fixture
            .store
            .sandbox_phases("provisioning")
            .mark_fencing_rollback(&operation, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused)
    );
    // A result that arrives after the ruling is refused, never half-stored.
    let material = late_result(&fixture, &intent);
    assert!(!fixture
        .custody
        .accept_issued_credential(
            &fixture.claim,
            CredentialIssuanceFence::Create(&operation),
            &intent,
            &material,
        )
        .await
        .unwrap());
    assert!(fixture
        .custody
        .get(&fixture.claim.id, 1)
        .await
        .unwrap()
        .is_none());
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert_eq!(fixture.peer.count_route("GET", "/api/v1/api-keys"), 0);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn accepted_dispatch_result_keeps_the_create_executing() {
    let mut fixture = Fixture::new("mint_lost_accept_wins").await;
    let operation = fixture.operation.clone().unwrap();
    let issuing = fixture.issue(1);
    let mint = fixture.prepare().await;
    accepted(mint);
    let issued = issuing.await.unwrap().unwrap().unwrap();
    // Acceptance committed first: the ruling leaves the operation alone and the
    // worker retries, so the next attempt replays the stored result.
    assert_eq!(
        rule(&fixture, LostIssuance::Settled).await,
        Confirmed::Superseded
    );
    assert!(matches!(
        create_issuance_refusal(&fixture.store, &operation, CredentialError::Uncertain).await,
        PhaseBError::RetryAfter(_)
    ));
    assert_eq!(phase(&fixture).await, OpExecPhase::Executing);
    let replay = fixture.issue(1).await.unwrap().unwrap().unwrap();
    assert_eq!(replay.authority, issued.authority);
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn successor_ends_a_create_whose_predecessor_lost_the_result() {
    let mut fixture = Fixture::new("mint_lost_successor").await;
    drop_dispatch(&mut fixture).await;
    fixture.takeover().await;
    let operation = fixture.operation.clone().unwrap();
    assert!(operation.lease.op_fence > operation.lease.originating_fence());
    // A failure that is not an uncertain issuance never reaches the ruling.
    assert!(matches!(
        create_issuance_refusal(
            &fixture.store,
            &operation,
            CredentialError::Unavailable("fixture dependency".into()),
        )
        .await,
        PhaseBError::RetryAfter(_)
    ));
    assert_eq!(phase(&fixture).await, OpExecPhase::Executing);
    assert!(matches!(
        create_issuance_refusal(&fixture.store, &operation, CredentialError::Uncertain).await,
        PhaseBError::Fatal
    ));
    assert_eq!(
        fixture
            .store
            .sandbox_phases("provisioning")
            .mark_fencing_rollback(&operation, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused)
    );
    assert_eq!(phase(&fixture).await, OpExecPhase::FencingRollback);
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    fixture.cleanup().await;
}
