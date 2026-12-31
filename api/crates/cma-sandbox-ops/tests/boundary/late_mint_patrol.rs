use std::{sync::Mutex, time::Duration};

use cma_auth::{auth::keys::OwnedKey, SecretValue};
use cma_sandbox_ops::{
    outbox_credential_rules::CredentialFailure,
    outbox_late_mint::{
        attempt_watch, run_pass, LateMintPassPort, LateMintPatrolPort, PatrolTuning, PatrolWatch,
        WatchDiagnostic, WatchOutcome, WatchStepError,
    },
    outbox_late_mint_rules::*,
    outbox_late_mint_state::{LateMintTargetStatus, LateMintWatchTargetState},
    outbox_pass::CurrentBucket,
    outbox_rules::{outbox_claim_live, AttemptError},
};
use layer2_core::SubjectId;

fn target() -> LateMintWatchTargetState {
    LateMintWatchTargetState {
        mint_op_id: "mint".into(),
        provider_identity: "provider".into(),
        request_digest: "original".into(),
        status: LateMintTargetStatus::Active,
        observed_key_ids: Vec::new(),
        revoked_key_ids: Vec::new(),
    }
}

#[test]
fn patrol_requires_every_target_to_close() {
    let exhausted = LateMintWatchTargetState {
        status: LateMintTargetStatus::Exhausted,
        ..target()
    };
    let revoked = LateMintWatchTargetState {
        status: LateMintTargetStatus::Revoked,
        revoked_key_ids: vec!["key-a".into()],
        ..target()
    };
    assert!(exhausted.is_closed());
    assert!(revoked.is_closed());
    assert!(!target().is_closed());
    assert!(!LateMintWatchTargetState {
        observed_key_ids: vec!["still-active".into()],
        ..revoked.clone()
    }
    .is_closed());
    assert_eq!(
        late_mint_closure(&[exhausted.clone(), target()]),
        PatrolClosure::Open
    );
    assert_eq!(
        late_mint_closure(&[exhausted.clone()]),
        PatrolClosure::Exhausted
    );
    assert_eq!(
        late_mint_closure(&[exhausted, revoked.clone()]),
        PatrolClosure::Revoked
    );
    assert_eq!(
        late_mint_closure(&[LateMintWatchTargetState {
            observed_key_ids: vec!["still-active".into()],
            ..revoked
        }]),
        PatrolClosure::Open
    );
}

#[test]
fn patrol_preserves_exact_clock_edges() {
    assert!(!outbox_claim_live(22, 22));
    assert!(outbox_claim_live(21, 22));
    assert_eq!(late_mint_budget(0, 1, 370), PatrolBudget::Configured);
    assert_eq!(
        late_mint_budget(0, 1, 1_000_000),
        PatrolBudget::LeaseMillis(1)
    );
    assert_eq!(
        late_mint_budget(i64::MIN, i64::MAX, u128::MAX),
        PatrolBudget::LeaseMillis(i64::MAX as u64)
    );
    assert_eq!(late_mint_delay(Some(1), 0), 1);
    assert_eq!(late_mint_delay(None, 0), 15_000);
    assert_eq!(
        patrol_observed_target(0, 0, 55, 55),
        ObservedPatrolTarget::Exhausted
    );
    assert_eq!(
        patrol_observed_target(0, 0, 54, 55),
        ObservedPatrolTarget::Open
    );
    assert_eq!(
        late_mint_publication(PatrolProgress::GrantUnavailable, 100, 0, 90),
        PatrolPublication::RescheduleGrant { due: 101 }
    );
    assert_eq!(
        late_mint_publication(
            PatrolProgress::Scanned {
                closure: PatrolClosure::Revoked,
                pre_read: 120
            },
            100,
            0,
            90
        ),
        PatrolPublication::Revoked { at: 120 }
    );
    assert_eq!(
        late_mint_publication(PatrolProgress::CustodyLost, 100, 0, 90),
        PatrolPublication::Hold
    );
    assert_eq!(
        patrol_fault(WatchStepError::CustodyLost, "grant"),
        (PatrolProgress::CustodyLost, None)
    );
}

#[test]
fn patrol_preserves_exact_key_selection() {
    assert_eq!(
        patrol_target_admission(LateMintTargetStatus::Active, "provider", "provider", ".."),
        PatrolTargetAdmission::Refuse
    );
    assert_eq!(
        patrol_target_admission(LateMintTargetStatus::Active, "foreign", "provider", "mint"),
        PatrolTargetAdmission::Refuse
    );
    assert_eq!(
        patrol_target_admission(LateMintTargetStatus::Active, "provider", "provider", "mint"),
        PatrolTargetAdmission::Inspect
    );
    let rows = [
        ("mint", "key-b"),
        ("other", "ignored"),
        ("mint", "key-a"),
        ("mint", "key-b"),
    ];
    assert_eq!(
        patrol_inventory_keys(&rows, "mint"),
        ["key-b", "key-a", "key-b"]
    );
    assert!(patrol_keys_changed(
        &["key-a".into(), "key-b".into()],
        &["key-b".into(), "key-a".into()]
    ));
    assert!(!patrol_keys_changed(&["key-a".into()], &["key-a".into()]));
    assert!(!patrol_confirmed_revocation(0, true));
    assert!(patrol_confirmed_revocation(0, false));
}

#[test]
fn patrol_keeps_legacy_target_codec_defaults() {
    let state: LateMintWatchTargetState = serde_json::from_value(serde_json::json!({
        "mint_op_id": "mint", "provider_identity": "provider", "request_digest": "original",
    }))
    .unwrap();
    assert_eq!(state, target());
    assert_eq!(serde_json::to_value(&state).unwrap()["status"], "active");
    assert!(
        serde_json::from_value::<LateMintWatchTargetState>(serde_json::json!({
            "mint_op_id": "mint", "provider_identity": "provider", "request_digest": "original",
            "unexpected": true,
        }))
        .is_err()
    );
}

#[test]
fn patrol_preserves_credential_failure_and_tag() {
    use AttemptError::*;

    assert!(matches!(
        patrol_credential_failure(CredentialFailure::Retry(ReauthorizationRequired)),
        WatchStepError::GrantUnavailable
    ));
    assert!(matches!(
        patrol_credential_failure(CredentialFailure::Permanent(ReauthorizationRequired)),
        WatchStepError::Transient(ReauthorizationRequired)
    ));
    assert!(matches!(
        patrol_credential_failure(CredentialFailure::Retry(Unavailable)),
        WatchStepError::Transient(Unavailable)
    ));
    assert!(matches!(
        patrol_credential_failure(CredentialFailure::CustodyLost),
        WatchStepError::CustodyLost
    ));
    for (error, tag) in [
        (Unavailable, "unavailable"),
        (ReauthorizationRequired, "reauthorization_required"),
        (AuthorityMismatch, "authority_mismatch"),
        (ProofUnavailable, "proof_unavailable"),
        (InvalidPayload, "invalid_payload"),
        (InvalidEnvelope, "invalid_envelope"),
        (CounterExhausted, "counter_exhausted"),
    ] {
        assert_eq!(error.as_str(), tag);
        assert_eq!(serde_json::to_value(error).unwrap(), tag);
        assert_eq!(
            serde_json::from_value::<AttemptError>(serde_json::json!(tag)).unwrap(),
            error
        );
    }
}

struct PatrolRecorder {
    calls: Mutex<Vec<&'static str>>,
    timeout_after_checkpoint: bool,
    inventory: &'static [&'static str],
    expected_keys: &'static [&'static str],
    deleted: Mutex<Vec<String>>,
}

impl PatrolRecorder {
    fn update(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

#[async_trait::async_trait]
impl LateMintPatrolPort for PatrolRecorder {
    type Claim = u64;
    type Error = ();
    type Disposition = u8;
    type Fault = &'static str;

    fn current(&self) -> bool {
        true
    }
    fn now(&self) -> i64 {
        500
    }
    fn provider_identity(&self) -> String {
        "provider".into()
    }
    fn unavailable(&self) -> &'static str {
        "unavailable"
    }
    fn authority_mismatch(&self) -> &'static str {
        "foreign"
    }
    fn reauthorization(&self) -> &'static str {
        "grant"
    }

    fn report(&self, diagnostic: WatchDiagnostic, fault: Option<Self::Fault>) {
        if self.timeout_after_checkpoint {
            assert!(matches!(diagnostic, WatchDiagnostic::ProviderError));
            assert_eq!(fault, Some("unavailable"));
        } else {
            assert!(matches!(diagnostic, WatchDiagnostic::Revoked(count)
                if count == self.expected_keys.len()));
            assert!(fault.is_none());
        }
        self.update("diagnostic");
    }

    fn metric(&self, label: &'static str) {
        assert_eq!(
            label,
            if self.timeout_after_checkpoint {
                "provider_error"
            } else {
                "revoked"
            }
        );
        self.update("metric");
    }

    async fn claim(&self, started: i64) -> Result<Option<(u64, i64)>, ()> {
        assert_eq!(started, 500);
        self.update("claim");
        Ok(Some((23, 1_000)))
    }

    async fn server_time_ms(&self) -> Result<i64, ()> {
        self.update("server time");
        Ok(501)
    }

    async fn token(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<SecretValue>, WatchStepError<Self::Fault>> {
        assert_eq!(owner.as_str(), "owner");
        self.update("token");
        Ok(Some(SecretValue::new("fixture-token".into())))
    }

    async fn list(&self, _: &SecretValue) -> Result<Vec<OwnedKey>, WatchStepError<Self::Fault>> {
        let first = !self.calls.lock().unwrap().contains(&"checkpoint");
        self.update("list");
        let mut keys = vec![OwnedKey {
            id: "foreign".into(),
            credential_id: "other".into(),
        }];
        if first {
            keys.extend(self.inventory.iter().map(|key| OwnedKey {
                id: (*key).into(),
                credential_id: "mint".into(),
            }));
        }
        Ok(keys)
    }

    async fn persist_keys(
        &self,
        claim: &u64,
        targets: &[LateMintWatchTargetState],
    ) -> Result<bool, ()> {
        assert_eq!(*claim, 23);
        assert_eq!(targets[0].observed_key_ids, self.expected_keys);
        self.update("checkpoint");
        Ok(true)
    }

    async fn revoke(&self, key: &str, _: &SecretValue) -> Result<(), WatchStepError<Self::Fault>> {
        self.deleted.lock().unwrap().push(key.into());
        self.update("delete");
        if self.timeout_after_checkpoint {
            std::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn key_active(
        &self,
        key: &str,
        _: &SecretValue,
    ) -> Result<bool, WatchStepError<Self::Fault>> {
        assert!(self.expected_keys.contains(&key));
        self.update("confirm absent");
        Ok(false)
    }

    async fn finish(
        &self,
        claim: &u64,
        outcome: WatchOutcome<Self::Fault>,
        finished: i64,
    ) -> Result<(u8, bool), ()> {
        assert_eq!(*claim, 23);
        if self.timeout_after_checkpoint {
            assert_eq!(finished, 500);
            assert!(matches!(
                outcome,
                WatchOutcome::Reschedule {
                    targets: None,
                    next_patrol_at_ms: 501,
                    last_error: Some("unavailable")
                }
            ));
        } else {
            assert_eq!(finished, 501);
            assert!(matches!(
                outcome,
                WatchOutcome::Revoked { targets, revoked_keys }
                    if targets[0].status == LateMintTargetStatus::Revoked
                        && targets[0].observed_key_ids.is_empty()
                        && targets[0].revoked_key_ids == self.expected_keys
                        && revoked_keys == self.expected_keys
            ));
        }
        self.update("finish");
        Ok((31, true))
    }
}

#[tokio::test(start_paused = true)]
async fn patrol_keeps_the_checkpoint_before_deletion() {
    let owner = SubjectId::new("owner");
    let targets = [target()];
    for timeout_after_checkpoint in [false, true] {
        let port = PatrolRecorder {
            calls: Mutex::default(),
            timeout_after_checkpoint,
            inventory: &["key-a"],
            expected_keys: &["key-a"],
            deleted: Mutex::default(),
        };
        let result = attempt_watch(
            &port,
            PatrolWatch {
                owner: &owner,
                targets: &targets,
                expires_at_ms: 2_000,
                attempts: 0,
            },
            PatrolTuning {
                backoff_override_ms: Some(0),
                effect_timeout: Duration::from_millis(1),
            },
        )
        .await
        .unwrap();
        assert_eq!(result, Some(31));
        let mut expected = vec![
            "claim",
            "server time",
            "token",
            "list",
            "checkpoint",
            "delete",
        ];
        if !timeout_after_checkpoint {
            expected.extend(["confirm absent", "list"]);
        }
        expected.extend(["diagnostic", "finish", "metric"]);
        assert_eq!(port.calls.into_inner().unwrap(), expected);
        assert_eq!(port.deleted.into_inner().unwrap(), ["key-a"]);
    }
}

#[tokio::test(start_paused = true)]
async fn patrol_normalizes_all_observed_and_revoked_keys() {
    let owner = SubjectId::new("owner");
    let targets = [LateMintWatchTargetState {
        observed_key_ids: vec!["key-c".into(), "key-b".into()],
        revoked_key_ids: vec!["key-b".into(), "key-a".into()],
        ..target()
    }];
    let port = PatrolRecorder {
        calls: Mutex::default(),
        timeout_after_checkpoint: false,
        inventory: &["key-b", "key-a", "key-b"],
        expected_keys: &["key-a", "key-b", "key-c"],
        deleted: Mutex::default(),
    };
    let result = attempt_watch(
        &port,
        PatrolWatch {
            owner: &owner,
            targets: &targets,
            expires_at_ms: 2_000,
            attempts: 0,
        },
        PatrolTuning {
            backoff_override_ms: None,
            effect_timeout: Duration::from_millis(1),
        },
    )
    .await
    .unwrap();
    assert_eq!(result, Some(31));
    assert_eq!(port.deleted.into_inner().unwrap(), port.expected_keys);
}

struct PassRecorder {
    settlement: Option<CredentialSettlement>,
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl LateMintPassPort for PassRecorder {
    type Candidate = u16;
    type Effects = Self;
    type Error = &'static str;

    fn credential_effects(&self) -> Option<(CredentialSettlement, &Self)> {
        self.settlement.map(|settlement| (settlement, self))
    }

    fn now(&self) -> i64 {
        self.calls.lock().unwrap().push("clock");
        47
    }

    async fn due_watches(
        &self,
        buckets: &[u16],
        at: i64,
        limit: u16,
    ) -> Result<Vec<u16>, Self::Error> {
        assert_eq!(buckets, [3, 7]);
        assert_eq!(at, 47);
        assert_eq!(limit, 32);
        self.calls.lock().unwrap().push("due");
        Ok(vec![7])
    }

    async fn attempt(
        &self,
        candidate: &u16,
        effects: &Self,
        member: &str,
        current: &CurrentBucket<'_>,
    ) -> Result<(), Self::Error> {
        assert!(std::ptr::eq(effects, self));
        assert_eq!(*candidate, 7);
        assert_eq!(member, "member");
        assert!(current(*candidate));
        assert!(!current(3));
        self.calls.lock().unwrap().push("attempt");
        Err("store")
    }

    fn deferred(&self, candidate: &u16, error: &Self::Error) {
        assert_eq!(*candidate, 7);
        assert_eq!(*error, "store");
        self.calls.lock().unwrap().push("deferred");
    }
}

#[tokio::test]
async fn patrol_pass_only_reads_direct_watches() {
    let direct = CredentialSettlement::from_receipts(false);
    let receipts = CredentialSettlement::from_receipts(true);
    assert_eq!(direct, CredentialSettlement::DirectRevocation);
    assert_eq!(receipts, CredentialSettlement::Receipts);

    for (settlement, expected) in [
        (None, &[][..]),
        (Some(receipts), &[][..]),
        (Some(direct), &["clock", "due", "attempt", "deferred"][..]),
    ] {
        let port = PassRecorder {
            settlement,
            calls: Mutex::default(),
        };
        let pass = run_pass(&port, &[3, 7], "member", &|bucket| bucket == 7);
        fn assert_send(_: &impl Send) {}
        assert_send(&pass);
        pass.await.unwrap();
        assert_eq!(port.calls.into_inner().unwrap(), expected);
    }
}
