//! A referenced credential debt pays a retirement's exact Mint only while it
//! is pending in a valid phase or canonically settled under that retirement.

use super::*;
use cma_sandbox_ops::outbox_payable_mint_rules::{payable_payload, payable_request};
use mongodb::bson::{doc, serialize_to_bson};

fn names_mint(row: &Document, mint: &CredentialTarget) -> Result<bool, WriterError> {
    let payload = payable_mint::decode_payable_payload(row)?;
    Ok(payable_request(payable_mint::mint_request(mint))
        .is_some_and(|mint| payable_payload(payload, &mint)))
}

const OWNER: &str = "fixture-owner";
const SANDBOX: &str = "sandbox-payable-mint";
const PROVIDER: &str = "fixture-provider";

fn origin(fence: u64) -> Origin {
    Origin {
        resource: DebtResource::Sandbox(SandboxId(SANDBOX.into())),
        sandbox_id: SandboxId(SANDBOX.into()),
        owner_id: SubjectId::new(OWNER),
        op_id: format!("fixture-op-{fence}"),
        op_fence: fence,
        write_fence: fence,
    }
}

fn mint_of(op: &str, provider: &str, digest: char) -> CredentialTarget {
    CredentialTarget::Mint {
        mint_op_id: op.into(),
        provider_identity: provider.into(),
        request_digest: digest.to_string().repeat(64),
    }
}

fn mint() -> CredentialTarget {
    mint_of("fixture-mint", PROVIDER, 'a')
}

fn key() -> CredentialTarget {
    CredentialTarget::Key {
        provider_identity: PROVIDER.into(),
        provider_key_id: "fixture-key".into(),
    }
}

/// A native pending credential row under the fence-7 origin.
fn native(payload: Document) -> Document {
    doc! {
        "kind": "credential_revoke", "status": "pending",
        "resource_kind": "sandbox", "resource_id": SANDBOX, "sandbox_id": SANDBOX,
        "owner_id": OWNER, "op_id": "fixture-op-7", "op_fence": 7_i64, "payload": payload,
    }
}

fn targets(targets: &[CredentialTarget]) -> Document {
    let targets: Vec<_> = targets
        .iter()
        .map(|target| serialize_to_bson(target).unwrap())
        .collect();
    doc! {"targets": targets}
}

/// A historical row without native lineage, naming its Mint by fields.
fn legacy(extra: Document) -> Document {
    let mut payload = doc! {
        "mint_op_id": "fixture-mint", "provider_identity": PROVIDER, "request_digest": "a".repeat(64),
    };
    payload.extend(extra);
    doc! {"kind": "credential_revoke", "status": "pending", "payload": payload}
}

#[test]
fn the_canonical_decoder_names_the_exact_mint_in_every_payload_shape() {
    let named = |row: &Document, target: &CredentialTarget| names_mint(row, target).unwrap();

    let both = native(targets(&[key(), mint()]));
    assert!(named(&both, &mint()));
    for other in [
        mint_of("fixture-mint", PROVIDER, 'b'),
        mint_of("fixture-mint", "another-provider", 'a'),
        mint_of("another-mint", PROVIDER, 'a'),
    ] {
        assert!(!named(&both, &other), "{other:?}");
    }
    assert!(!named(&native(targets(&[key()])), &mint()));

    // A historical Mint pays only in the shape the worker can dispatch.
    assert!(named(&legacy(doc! {}), &mint()));
    assert!(!named(
        &legacy(doc! {}),
        &mint_of("fixture-mint", PROVIDER, 'b')
    ));
    assert!(!named(
        &legacy(doc! {"legacy_provider_key_ids": ["fixture-key"]}),
        &mint()
    ));
    assert!(!named(&legacy(doc! {"legacy_unobserved": true}), &mint()));

    // A rolled-back guard names its own issuance key with the prepared identity.
    let guard = origin(7);
    let issuance = guard.key_tree().credential_issuance_key();
    let mut row = native(doc! {"mint_op_id": issuance.as_str()});
    row.insert(
        "prepared",
        doc! {"provider_identity": PROVIDER, "request_digest": "a".repeat(64)},
    );
    row.insert(
        "guard_resolution",
        serialize_to_bson(&GuardResolution::RollbackActivated).unwrap(),
    );
    let prepared = mint_of(issuance.as_str(), PROVIDER, 'a');
    assert!(named(&row, &prepared));
    assert!(!named(&row, &mint_of(issuance.as_str(), PROVIDER, 'b')));
    // Without its resolution the guard is in no payable phase.
    row.remove("guard_resolution");
    assert!(!named(&row, &prepared));
}

mod mongo {
    use super::*;
    use mongodb::options::{ReadConcern, WriteConcern};
    use mongodb::{Client, Database};

    struct Fixture {
        db: Database,
        store: OutboxDebtStore,
        key: String,
    }

    async fn tx(client: &Client) -> ClientSession {
        let mut session = client.start_session().await.unwrap();
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        session
    }

    impl Fixture {
        /// One pending credential debt naming a Key and the Mint, written by
        /// the canonical writer under its retiring parent.
        async fn open() -> Self {
            let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
            let client = Client::with_uri_str(uri).await.unwrap();
            let db = client.database(&format!("payable_mint_{}", uuid::Uuid::new_v4().simple()));
            let store = OutboxDebtStore::new(&db);
            let origin = origin(7);
            db.collection::<Document>("sandboxes")
                .insert_one(doc! {
                    "_id": SANDBOX, "status": "retiring", "owner": OWNER, "revision": 1_i64,
                    "op_lease": {"op_id": &origin.op_id, "op_fence": 7_i64,
                                 "op_kind": "retire_sandbox", "phase": "executing"},
                    "owner_slot_released": true,
                    "owner_slot_release_origin": {"op_id": &origin.op_id, "op_fence": 7_i64},
                })
                .await
                .unwrap();
            let mut session = tx(&client).await;
            let intent = PendingIntent::CredentialRevoke(vec![key(), mint()]);
            assert_eq!(
                store
                    .upsert_pending(&mut session, &origin, &[intent], 2)
                    .await
                    .unwrap(),
                [InsertOutcome::Inserted]
            );
            session.commit_transaction().await.unwrap();
            Self {
                db,
                store,
                key: origin.debt_key(CREDENTIAL),
            }
        }

        async fn row(&self) -> Document {
            self.store
                .rows
                .find_one(doc! {"_id": &self.key})
                .await
                .unwrap()
                .unwrap()
        }

        async fn payable_for(&self, retirement: &Origin, target: &CredentialTarget) -> bool {
            let row = self.row().await;
            let mut session = tx(self.db.client()).await;
            let payable = self
                .store
                .reference_payable_mint(&mut session, &row, retirement, target)
                .await
                .unwrap();
            session.abort_transaction().await.unwrap();
            payable
        }

        async fn payable(&self) -> bool {
            self.payable_for(&origin(7), &mint()).await
        }

        async fn claim(&self) -> (ClaimToken, i64) {
            let now = self
                .db
                .run_command(doc! {"hello": 1})
                .await
                .unwrap()
                .get_datetime("localTime")
                .unwrap()
                .timestamp_millis();
            let candidate = self
                .store
                .due_in(&[origin(7).shard_id()], now, 8)
                .await
                .unwrap()
                .into_iter()
                .find(|debt| debt.debt_key == self.key)
                .expect("the debt is due");
            let ClaimOutcome::Claimed(claim) = self
                .store
                .claim_in(&candidate, "fixture-member", now, now + 60_000)
                .await
                .unwrap()
            else {
                panic!("the pending debt is claimable");
            };
            (claim, now)
        }

        async fn finish(&self, outcome: AttemptResult) -> Document {
            let (claim, now) = self.claim().await;
            self.store.finish_claim(&claim, outcome, now).await.unwrap();
            self.row().await
        }

        async fn discard(self) {
            self.db.drop().await.unwrap();
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn pending_held_or_claimed_debt_pays_its_exact_mint() {
        let f = Fixture::open().await;
        assert!(f.payable().await);
        // A later retirement of the same Sandbox also references it.
        assert!(f.payable_for(&origin(9), &mint()).await);

        let (claim, now) = f.claim().await;
        assert!(f.row().await.get_document("claim").is_ok());
        assert!(f.payable().await, "an active claim keeps the debt payable");

        let error = AttemptError::ReauthorizationRequired;
        f.store
            .finish_claim(&claim, AttemptResult::Hold { error }, now)
            .await
            .unwrap();
        let held = f.row().await;
        assert_eq!(held.get_str("status").unwrap(), "pending");
        assert!(held.get_document("hold").is_ok());
        assert!(f.payable().await, "a held debt stays payable");
        f.discard().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn settled_debt_pays_only_with_its_canonical_receipt() {
        let f = Fixture::open().await;
        let settled = f
            .finish(AttemptResult::Settled {
                evidence_id: "fixture-revocation".into(),
            })
            .await;
        assert_eq!(settled.get_str("status").unwrap(), "settled");
        assert!(f.payable().await);
        assert!(!f.payable_for(&origin(5), &mint()).await);

        // A receipt carrying another effect's finality proof is not canonical.
        f.store
            .rows
            .update_one(
                doc! {"_id": &f.key},
                doc! {"$set": {"settlement.reservation_finality": {"evidence_id": "foreign"}}},
            )
            .await
            .unwrap();
        assert!(!f.payable().await);
        f.discard().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn dead_letter_pays_nothing() {
        let f = Fixture::open().await;
        let dead = f
            .finish(AttemptResult::DeadLetter {
                error: AttemptError::AuthorityMismatch,
            })
            .await;
        assert_eq!(dead.get_str("status").unwrap(), "dead_letter");
        assert!(!f.payable().await);
        f.discard().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn another_target_fence_or_retirement_pays_nothing() {
        let f = Fixture::open().await;
        let retirement = origin(7);
        for target in [
            mint_of("fixture-mint", PROVIDER, 'b'),
            mint_of("fixture-mint", "another-provider", 'a'),
            mint_of("another-mint", PROVIDER, 'a'),
        ] {
            assert!(!f.payable_for(&retirement, &target).await, "{target:?}");
        }

        // An earlier retirement, or the same fence under another operation.
        assert!(!f.payable_for(&origin(5), &mint()).await);
        let mut renamed = origin(7);
        renamed.op_id = "fixture-other-op".into();
        assert!(!f.payable_for(&renamed, &mint()).await);

        // Another owner or Sandbox.
        let mut foreign = origin(7);
        foreign.owner_id = SubjectId::new("another-owner");
        assert!(!f.payable_for(&foreign, &mint()).await);
        let mut elsewhere = origin(9);
        elsewhere.sandbox_id = SandboxId("another-sandbox".into());
        elsewhere.resource = DebtResource::Sandbox(elsewhere.sandbox_id.clone());
        assert!(!f.payable_for(&elsewhere, &mint()).await);

        // A Key is not a Mint target.
        let row = f.row().await;
        let mut session = tx(f.db.client()).await;
        assert!(matches!(
            f.store
                .reference_payable_mint(&mut session, &row, &retirement, &key())
                .await,
            Err(WriterError::Invalid("payable mint target"))
        ));
        session.abort_transaction().await.unwrap();
        f.discard().await;
    }
}
