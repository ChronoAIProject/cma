use std::sync::Mutex;

use bson::{doc, Document};
use cma_sandbox_ops::{
    outbox_pool_rollback::*,
    outbox_pool_rollback_rules::{
        rollback_unsent_journal, PoolCheckpointFields, RollbackClaimIdentity,
        RollbackDispatchObservation, RollbackGuardClaim, RollbackJournalGuard, RollbackPostOrigin,
    },
};
use cma_types::{CompensationDebtKind, OutboxStatus};

struct Recorder {
    calls: Mutex<Vec<&'static str>>,
    state: OutboxStatus,
    kind: CompensationDebtKind,
    row: Document,
    parent: Option<Document>,
    sandbox: &'static str,
    stored_uid: Option<&'static str>,
    prepared_refill: bool,
    fence_count: u64,
}

impl Recorder {
    fn record(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            calls: Mutex::default(),
            state: OutboxStatus::GuardPending,
            kind: CompensationDebtKind::PoolClaimCleanup,
            row: doc! {"op_id": "provision", "op_fence": 7_i64},
            parent: None,
            sandbox: "sandbox",
            stored_uid: None,
            prepared_refill: false,
            fence_count: 1,
        }
    }
}

#[async_trait::async_trait]
impl PoolRollbackPort for Recorder {
    type Error = &'static str;
    type Transaction = u8;
    type Guard = ();
    type Debt = ();
    type Journal = ();
    type Activation = ();

    fn validate_field(&self, value: &str) -> Result<(), Self::Error> {
        self.record("validate field");
        if value.is_empty() {
            Err("empty field")
        } else {
            Ok(())
        }
    }

    fn validate_activation(&self, _: &()) -> Result<(), Self::Error> {
        self.record("prepare activation");
        Ok(())
    }

    fn original_claim<'a>(&self, _: &'a ()) -> RollbackGuardClaim<'a> {
        RollbackGuardClaim {
            key: "key",
            name: "claim",
        }
    }

    fn original_debt_key<'a>(&self, _: &'a ()) -> &'a str {
        "debt"
    }

    fn status(&self, _: &Document) -> Result<OutboxStatus, Self::Error> {
        Ok(self.state)
    }

    fn kind(&self, _: &Document) -> Result<CompensationDebtKind, Self::Error> {
        Ok(self.kind)
    }

    fn sandbox_id<'a>(&self, row: &'a Document) -> Result<&'a str, Self::Error> {
        row.get_str("sandbox_id").map_err(|_| "missing Sandbox")
    }

    fn guard_debt(&self, _: &Document) -> Result<(), Self::Error> {
        self.record("guard debt");
        Ok(())
    }

    fn settlement_debt(&self, _: &Document) -> Result<(), Self::Error> {
        self.record("settlement debt");
        Ok(())
    }

    fn stored_claim<'a>(&self, _: &'a ()) -> RollbackStoredClaim<'a> {
        RollbackStoredClaim {
            claim: RollbackGuardClaim {
                key: "key",
                name: "claim",
            },
            pool: "pool",
            sandbox: self.sandbox,
            uid: self.stored_uid,
            prepared_refill: self.prepared_refill,
        }
    }

    fn journal(&self, _: &Document) -> Option<()> {
        self.record("original journal");
        Some(())
    }

    fn stored_journal<'a>(&self, _: &'a ()) -> RollbackStoredJournal<'a> {
        RollbackStoredJournal {
            claim: RollbackGuardClaim {
                key: "key",
                name: "claim",
            },
            debt_key: "debt",
            pool: "pool",
            operation: "provision",
            fence: 7,
        }
    }

    fn normalize_claim(&self, name: &str) -> String {
        assert_eq!(name, "claim");
        "typed-claim".into()
    }

    fn refuse(&self, reason: RollbackRefusal) -> Self::Error {
        match reason {
            RollbackRefusal::Missing => "missing",
            RollbackRefusal::Superseded => "superseded",
            RollbackRefusal::GuardSandbox => "guard sandbox",
            RollbackRefusal::GuardKey => "guard key",
            RollbackRefusal::SettlementKind => "settlement kind",
            RollbackRefusal::SettlementKey => "settlement key",
            RollbackRefusal::CheckpointUid => "checkpoint UID",
            RollbackRefusal::RecordedUid => "recorded UID",
        }
    }

    async fn checkpoint(
        &self,
        filter: Document,
        update: Document,
    ) -> Result<Option<Document>, Self::Error> {
        self.record("checkpoint");
        assert_eq!(
            filter,
            doc! {"_id":"debt", "payload.claim_uid":{"$in":[null,"claim-uid"]}, "payload.last_known_pvc_uid":{"$in":[null,"pvc-uid"]}}
        );
        let values = update.get_document("$set").unwrap();
        assert_eq!(
            values.keys().collect::<Vec<_>>(),
            ["payload.claim_uid", "payload.last_known_pvc_uid"]
        );
        assert_eq!(
            values,
            &doc! {"payload.claim_uid":"claim-uid", "payload.last_known_pvc_uid":"pvc-uid"}
        );
        Ok(Some(doc! {"payload": {"checkpoint": true}}))
    }

    async fn begin(&self) -> Result<u8, Self::Error> {
        self.record("begin");
        Ok(9)
    }

    async fn fence_parent(&self, tx: &mut u8, _: (), now: i64) -> Result<bool, Self::Error> {
        assert_eq!((*tx, now), (9, 19));
        self.record("fence parent");
        Ok(true)
    }

    async fn read(&self, tx: &mut u8, key: &str) -> Result<Option<Document>, Self::Error> {
        assert_eq!((*tx, key), (9, "debt"));
        self.record("read");
        Ok(Some(self.row.clone()))
    }

    async fn activate(&self, tx: &mut u8, key: &str, now: i64) -> Result<(), Self::Error> {
        assert_eq!((*tx, key, now), (9, "debt", 19));
        self.record("activate");
        Ok(())
    }

    async fn commit(&self, tx: &mut u8) -> Result<(), Self::Error> {
        assert_eq!(*tx, 9);
        self.record("commit");
        Ok(())
    }

    async fn abort(&self, tx: &mut u8) -> Result<(), Self::Error> {
        assert_eq!(*tx, 9);
        self.record("abort");
        Ok(())
    }

    async fn read_parent(
        &self,
        tx: &mut u8,
        sandbox: &str,
    ) -> Result<Option<Document>, Self::Error> {
        assert_eq!((*tx, sandbox), (9, "sandbox"));
        self.record("read parent");
        Ok(self.parent.clone())
    }

    async fn fence_unsent(&self, tx: &mut u8, sandbox: &str, now: i64) -> Result<u64, Self::Error> {
        assert_eq!((*tx, sandbox, now), (9, "sandbox", 19));
        self.record("fence unsent");
        Ok(self.fence_count)
    }
}

#[tokio::test]
async fn rollback_checkpoint_keeps_order() {
    let port = Recorder::default();
    let mut current = doc! {"_id":"debt", "payload":{"original":true}};
    let none = PoolCheckpointFields {
        claim_uid: None,
        sandbox_name: None,
        sandbox_uid: None,
        pvc_uid: None,
    };
    assert_eq!(
        checkpoint_pool_claim(&port, doc! {"_id":"debt"}, &mut current, none).await,
        Ok(true)
    );
    assert!(port.calls.lock().unwrap().is_empty());
    let fields = PoolCheckpointFields {
        claim_uid: Some("claim-uid"),
        pvc_uid: Some("pvc-uid"),
        ..none
    };
    assert_eq!(
        checkpoint_pool_claim(&port, doc! {"_id":"debt"}, &mut current, fields).await,
        Ok(true)
    );
    assert_eq!(current, doc! {"_id":"debt", "payload":{"checkpoint":true}});
    assert_eq!(
        *port.calls.lock().unwrap(),
        ["validate field", "validate field", "checkpoint"]
    );
    let bad = PoolCheckpointFields {
        pvc_uid: Some(""),
        ..fields
    };
    port.calls.lock().unwrap().clear();
    assert_eq!(
        checkpoint_pool_claim(&port, doc! {"_id":"debt"}, &mut current, bad).await,
        Err("empty field")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        ["validate field", "validate field"]
    );
}

#[tokio::test]
async fn rollback_guard_and_journal_preserve_original_custody() {
    let port = Recorder {
        row: doc! {"sandbox_id":"sandbox"},
        ..Recorder::default()
    };
    assert_eq!(
        activate_rollback_guard(&port, &(), "sandbox", 19).await,
        Ok(RollbackClaimGuardState::ActivatedPending)
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "validate field",
            "validate field",
            "validate field",
            "prepare activation",
            "begin",
            "fence parent",
            "read",
            "guard debt",
            "activate",
            "commit"
        ]
    );

    let port = Recorder {
        row: doc! {"sandbox_id":"foreign"},
        ..Recorder::default()
    };
    assert_eq!(
        activate_rollback_guard(&port, &(), "sandbox", 19).await,
        Err("guard sandbox")
    );
    assert_eq!(
        &port.calls.lock().unwrap()[5..],
        ["fence parent", "read", "abort"]
    );

    let port = Recorder {
        kind: CompensationDebtKind::HomeStorageRelease,
        row: Document::new(),
        ..Recorder::default()
    };
    assert_eq!(
        activate_rollback_guard(&port, &(), "sandbox", 19).await,
        Err("guard sandbox")
    );
    assert_eq!(
        &port.calls.lock().unwrap()[5..],
        ["fence parent", "read", "abort"]
    );

    let port = Recorder {
        state: OutboxStatus::Pending,
        row: doc! {"sandbox_id":"sandbox"},
        ..Recorder::default()
    };
    assert_eq!(
        activate_rollback_guard(&port, &(), "sandbox", 19).await,
        Ok(RollbackClaimGuardState::Pending)
    );
    assert_eq!(
        &port.calls.lock().unwrap()[5..],
        ["fence parent", "read", "guard debt", "abort"]
    );

    let port = Recorder {
        state: OutboxStatus::Settled,
        row: doc! {"sandbox_id":"sandbox", "settlement":{"evidence_id":"pool_claim_adopted"}},
        ..Recorder::default()
    };
    assert_eq!(
        activate_rollback_guard(&port, &(), "sandbox", 19).await,
        Ok(RollbackClaimGuardState::NotCurrent)
    );
    assert_eq!(
        &port.calls.lock().unwrap()[5..],
        ["fence parent", "read", "guard debt", "abort"]
    );

    let mut session = 9;
    let port = Recorder {
        stored_uid: Some("original-uid"),
        ..Recorder::default()
    };
    assert_eq!(
        verify_rollback_finality(
            &port,
            &mut session,
            "debt",
            "key",
            "k8s-claim-absent:typed-claim:uid:other",
            19
        )
        .await,
        Err("checkpoint UID")
    );
    assert_eq!(*port.calls.lock().unwrap(), ["read", "settlement debt"]);

    for (stored_uid, evidence, result) in [
        (
            "original-uid",
            "k8s-claim-absent:typed-claim:uid:original-uid",
            Ok(true),
        ),
        (
            "original-uid",
            "k8s-claim-absent:other-claim:uid:original-uid",
            Err("checkpoint UID"),
        ),
        (
            "original-uid",
            "k8s-claim-absent:typed-claim:uid:",
            Err("checkpoint UID"),
        ),
        ("旧-id", "k8s-claim-absent:typed-claim:uid:旧-id", Ok(true)),
    ] {
        let port = Recorder {
            stored_uid: Some(stored_uid),
            prepared_refill: true,
            ..Recorder::default()
        };
        assert_eq!(
            verify_rollback_finality(&port, &mut session, "debt", "key", evidence, 19).await,
            result
        );
        assert_eq!(*port.calls.lock().unwrap(), ["read", "settlement debt"]);
    }

    let parent = |version: i32| {
        doc! {
            "status": "failed",
            "op_create_allocation_dispatch": {"provider_post_version": version, "op_id":"provision", "origin_fence":7_i64},
        }
    };
    for (version, matched, result) in [(1, 1, true), (1, 2, false), (2, 1, false)] {
        let port = Recorder {
            parent: Some(parent(version)),
            fence_count: matched,
            ..Recorder::default()
        };
        assert_eq!(
            verify_rollback_finality(
                &port,
                &mut session,
                "debt",
                "key",
                "k8s-claim-absent:typed-claim",
                19
            )
            .await,
            Ok(result)
        );
        let calls = port.calls.into_inner().unwrap();
        assert_eq!(
            &calls[..4],
            ["read", "settlement debt", "read parent", "original journal"]
        );
        assert_eq!(
            calls.get(4).copied(),
            (version == 1).then_some("fence unsent")
        );
    }

    let claim = RollbackClaimIdentity {
        debt_key: "debt",
        claim_key: "key",
        pool: "pool",
        normalized_claim: "typed-claim",
    };
    let origin = RollbackPostOrigin {
        operation: Some("provision"),
        fence: Some(7),
    };
    assert!(!rollback_unsent_journal(
        claim,
        origin,
        Some(RollbackJournalGuard {
            identity: RollbackClaimIdentity {
                pool: "other",
                ..claim
            },
            operation: "provision",
            fence: 7
        }),
        Some(RollbackDispatchObservation {
            version: Some(1),
            origin
        }),
    ));
}
