//! A credential debt's provider proof settles only together with its exact
//! retired local custody. Ambiguous custody keeps the debt owed and every local
//! row intact; once custody is exact, one transaction removes it and settles
//! the debt, and the same claim can neither settle nor delete again.

use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::store::outbox_debts::AttemptError;
use mongodb::bson::Bson;

const LATE_KEY: &str = "fixture-late-key";

impl Sealed {
    async fn parent(&self) -> Document {
        self.database
            .collection::<Document>("sandboxes")
            .find_one(doc! {"_id": self.receipt.sandbox_id.as_str()})
            .await
            .unwrap()
            .unwrap()
    }

    async fn due(&self, key: &str) -> DebtCandidate {
        let shard = sandbox_shard_id(self.receipt.sandbox_id.as_str());
        let now = DateTime::now().timestamp_millis();
        let due = self.store.outbox_debts().due_in(&[shard], now, 8).await;
        due.unwrap()
            .into_iter()
            .find(|debt| debt.debt_key == key)
            .expect("the debt is due")
    }

    /// The composed Outbox dependencies the worker would use for this fixture.
    fn dependencies(&self) -> crate::outbox::worker::OutboxDependencies {
        let effects =
            super::super::credential_effects(self.issuer.clone(), Arc::new(Grants), false, true);
        super::super::dependencies(
            &self.store,
            DispatchRouting::fixture(),
            Arc::new(tokio::sync::Notify::new()),
            Workers::new().get("outbox"),
            super::super::OutboxEffects {
                adapter: Arc::new(NativeHomes::new(&self.base)),
                credentials: Some(effects),
                channels: None,
            },
        )
    }

    /// The grace-time producer's envelope for one late provider key under the
    /// original seal's operation and fence.
    fn supplemental(&self, key_id: &str) -> Document {
        let (sandbox, owner) = (
            self.receipt.sandbox_id.as_str(),
            self.receipt.owner.as_str(),
        );
        let op_fence = i64::try_from(self.receipt.op_fence).unwrap();
        let issuer = self.issuer.provider_identity();
        let identity =
            doc! {"provider_identity": &issuer, "provider_key_id": key_id, "generation": 2_i64};
        let key = layer2_core::profiles::content_digest(&(
            "retirement-credential-supplement-v1",
            sandbox,
            owner,
            self.receipt.op_id.as_str(),
            op_fence,
            &identity,
        ))
        .unwrap();
        let target = CredentialTarget::Key {
            provider_identity: issuer,
            provider_key_id: key_id.into(),
        };
        let target = mongodb::bson::serialize_to_document(&target).unwrap();
        doc! {
            "_id": &key, "debt_key": &key,
            "kind": CompensationDebtKind::CredentialRevoke.as_str(),
            "resource_kind": "sandbox", "resource_id": sandbox,
            "sandbox_id": sandbox, "owner_id": owner,
            "op_id": self.receipt.op_id.as_str(), "op_fence": op_fence,
            "shard_id": i32::from(sandbox_shard_id(sandbox)), "source_guard": Bson::Null,
            "payload": {"targets": [&target]},
            "credential_issuance_authority": {
                "owner_id": owner, "sandbox_id": sandbox,
                "targets": [{
                    "target": &target,
                    "issuance": {
                        "mint_op_id": "mint_00000000-0000-4000-8000-000000000037",
                        "request_digest": "d".repeat(64),
                        "generation": 2_i64,
                    },
                }],
            },
            "retirement_credential_supplement": identity,
            "status": "pending", "created_at_ms": 1_i64, "next_attempt_at_ms": 1_i64,
            "attempts": 0_i64,
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ambiguous_custody_keeps_the_debt_owed_until_exact_custody_settles_with_it() {
    let f = sealed("sbx_se7_custody_settlement").await;
    let parent = f
        .store
        .get_sandbox(&f.receipt.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    // A second generation of the same provider key makes local custody ambiguous.
    custody(&f.database)
        .await
        .seed_managed_material_fixture(&material(&parent, 2))
        .await;
    assert_eq!(f.custody_rows().await, 2);

    let outbox = f.store.outbox_debts();
    let now = DateTime::now().timestamp_millis();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(&f.credential, "fixture-custody-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the sealed credential debt is claimable");
    };
    let settled = || AttemptResult::Settled {
        evidence_id: "fixture-provider-absent".into(),
    };
    let refused = outbox.finish_claim(&claim, settled(), now).await;
    assert!(
        matches!(
            refused,
            Err(WriterError::Invalid("retired credential custody authority"))
        ),
        "{refused:?}"
    );
    let owed = f.debt().await;
    assert_eq!(owed.get_str("status").unwrap(), "pending");
    assert!(owed.get("settlement").is_none());
    assert!(owed.get_document("claim").is_ok(), "the claim stays live");
    assert_eq!(
        f.custody_rows().await,
        2,
        "the aborted settlement deleted nothing"
    );
    assert_eq!(f.publish().await, RetirementPublication::Pending);
    assert!(
        f.parent().await.get("retirement_custody_fence").is_none(),
        "the aborted settlement also rolled back its parent fence"
    );

    // Only the sealed original generation remains.
    f.database
        .collection::<Document>("sandbox_credentials")
        .delete_one(doc! {"_id": format!("{}:{:020}", parent.id.as_str(), 2)})
        .await
        .unwrap();
    assert_eq!(
        outbox.finish_claim(&claim, settled(), now).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(f.custody_rows().await, 0);
    assert_eq!(
        f.parent()
            .await
            .get_i64("retirement_custody_fence")
            .unwrap(),
        1,
        "the committed settlement write-fenced its retirement parent once"
    );
    let row = f.debt().await;
    assert_eq!(row.get_str("status").unwrap(), "settled");
    assert_eq!(
        row.get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        "fixture-provider-absent"
    );
    assert!(row.get("claim").is_none());
    assert_eq!(
        outbox.finish_claim(&claim, settled(), now).await.unwrap(),
        WriteDisposition::Superseded
    );
    assert!(matches!(
        f.publish().await,
        RetirementPublication::Retired { .. }
    ));
    f.server.abort();
    f.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn supplemental_debt_is_payable_only_while_its_parent_seal_names_its_key() {
    let f = sealed("sbx_se7_supplement_link").await;
    let row = f.supplemental(LATE_KEY);
    let key = row.get_str("_id").unwrap().to_owned();
    f.rows().insert_one(&row).await.unwrap();
    // Without the parent's membership no provider request may be made.
    assert!(matches!(
        f.due(&key).await.payload,
        DebtPayload::Invalid(AttemptError::InvalidPayload)
    ));

    f.database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": f.receipt.sandbox_id.as_str()},
            doc! {"$addToSet": {"retirement_credential_supplement_keys": &key}},
        )
        .await
        .unwrap();
    let candidate = f.due(&key).await;
    let DebtPayload::Credentials(targets) = &candidate.payload else {
        panic!("the sealed supplemental key is payable");
    };
    assert_eq!(
        targets.as_slice(),
        &[CredentialTarget::Key {
            provider_identity: f.issuer.provider_identity(),
            provider_key_id: LATE_KEY.into(),
        }]
    );
    let parent = f
        .store
        .get_sandbox(&f.receipt.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut late_material = material(&parent, 2);
    late_material.authority.provider_key_id = LATE_KEY.into();
    custody(&f.database)
        .await
        .seed_managed_material_fixture(&late_material)
        .await;
    assert_eq!(f.custody_rows().await, 2);
    let local = f.database.collection::<Document>("sandbox_credentials");
    let original_record = local
        .find_one(doc! {"sandbox_id": parent.id.as_str(), "provider_key_id": ISSUED})
        .await
        .unwrap()
        .unwrap();
    let late_record = local
        .find_one(doc! {"sandbox_id": parent.id.as_str(), "provider_key_id": LATE_KEY})
        .await
        .unwrap()
        .unwrap();
    let keys = {
        let mut keys = f.ledger.keys.lock().unwrap();
        assert!(keys
            .insert(LATE_KEY.into(), "late fixture key".into())
            .is_none());
        keys.clone()
    };
    let original_debt = f.debt().await;

    assert!(f
        .dependencies()
        .attempt_discovered(&candidate)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        *f.ledger.deletes.lock().unwrap(),
        vec![(LATE_KEY.to_owned(), 204_u16)]
    );
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 2);
    let mut expected_keys = keys;
    expected_keys.remove(LATE_KEY).unwrap();
    assert_eq!(*f.ledger.keys.lock().unwrap(), expected_keys);
    assert_eq!(f.debt().await, original_debt);
    assert_eq!(f.custody_rows().await, 1);
    assert_eq!(
        local
            .find_one(doc! {"_id": &original_record["_id"]})
            .await
            .unwrap(),
        Some(original_record),
    );
    assert!(local
        .find_one(doc! {"_id": &late_record["_id"]})
        .await
        .unwrap()
        .is_none());
    let row = f
        .rows()
        .find_one(doc! {"_id": &key})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "settled");
    assert!(row.get("claim").is_none());
    assert!(row.get_document("settlement").is_ok());
    f.server.abort();
    f.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn supplemental_debt_unlinked_after_discovery_is_refused_before_any_provider_call() {
    let f = sealed("sbx_se7_supplement_claim_race").await;
    let row = f.supplemental(LATE_KEY);
    let key = row.get_str("_id").unwrap().to_owned();
    f.rows().insert_one(&row).await.unwrap();
    let parents = f.database.collection::<Document>("sandboxes");
    let parent = doc! {"_id": f.receipt.sandbox_id.as_str()};
    let membership = |op: &str| doc! {op: {"retirement_credential_supplement_keys": &key}};
    parents
        .update_one(parent.clone(), membership("$addToSet"))
        .await
        .unwrap();
    // Discovered while the parent seal still names the key.
    let discovered = f.due(&key).await;
    assert!(matches!(discovered.payload, DebtPayload::Credentials(_)));

    // The membership is gone before the claim is acquired.
    parents
        .update_one(parent, membership("$pull"))
        .await
        .unwrap();
    let settled = f.dependencies().attempt_discovered(&discovered).await;
    assert_eq!(settled.unwrap(), None);
    assert_eq!(
        f.ledger.requests.load(Ordering::SeqCst),
        0,
        "the stale discovery payload reached no provider"
    );
    let row = f
        .rows()
        .find_one(doc! {"_id": &key})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "dead_letter");
    assert!(row.get("claim").is_none());
    assert!(row.get("settlement").is_none());
    f.server.abort();
    f.database.drop().await.unwrap();
}
