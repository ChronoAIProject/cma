//! A parked credential debt sends only under the owner authority it recorded
//! as admitted. A newer qualified grant replaces the admission without
//! sending, and the successor claim sends with it. A mismatched scope or a
//! grant no newer than the sealed original leaves the debt parked, unsent.

use std::collections::VecDeque;

use layer2_core::sandbox::RetirementAuthorityVersion;

use super::*;
use crate::sandbox::{CredentialError, RetirementAuthorityObservation};

const ORIGINAL: RetirementAuthorityVersion = RetirementAuthorityVersion {
    grant: [37; 16],
    scope: [31; 32],
    granted_at_ms: 1_700_000_000_000,
    token_generation: Some(6),
};

fn version(grant: u8, newer_by: u64, generation: u64) -> RetirementAuthorityVersion {
    RetirementAuthorityVersion {
        grant: [grant; 16],
        granted_at_ms: ORIGINAL.granted_at_ms + newer_by,
        token_generation: Some(generation),
        ..ORIGINAL
    }
}

/// The owner's recovered authority. The original path has no grant; each
/// qualification observes the next scripted version, and the last one stays.
#[derive(Default)]
struct Authority {
    granted: AtomicBool,
    script: Mutex<VecDeque<RetirementAuthorityVersion>>,
    observed: Mutex<Vec<RetirementAuthorityVersion>>,
}

#[async_trait::async_trait]
impl OwnerTokenSource for Authority {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(None)
    }

    async fn retirement_token(&self, _: &Sandbox) -> Result<Option<SecretValue>, String> {
        Ok(self
            .granted
            .load(Ordering::SeqCst)
            .then(|| SecretValue::new(GRANT.into())))
    }

    async fn retirement_authority_version(
        &self,
        _: &Sandbox,
        token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        assert_eq!(token.expose(), GRANT);
        let mut script = self.script.lock().unwrap();
        let next = if script.len() > 1 {
            script.pop_front()
        } else {
            script.front().copied()
        };
        self.observed.lock().unwrap().extend(next);
        Ok(next.map(|version| RetirementAuthorityObservation {
            consent_scope: version.scope,
            version,
        }))
    }
}

impl Authority {
    fn grant(&self, script: &[RetirementAuthorityVersion]) {
        *self.script.lock().unwrap() = script.iter().copied().collect();
        self.granted.store(true, Ordering::SeqCst);
    }

    fn observed(&self) -> Vec<RetirementAuthorityVersion> {
        self.observed.lock().unwrap().clone()
    }

    async fn await_observed(&self, version: RetirementAuthorityVersion) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while !self.observed().contains(&version) {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("a claim observes the owner's recovered authority");
    }
}

async fn parked(f: &Sealed) {
    f.await_debt(|row| row.get_str("last_error").ok() == Some("reauthorization_required"))
        .await;
}

fn admitted_grant(row: &Document) -> Option<String> {
    row.get_document("reauthorization_admission")
        .ok()
        .map(|admission| admission.get_str("grant_id").unwrap().to_owned())
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn replacement_admission_releases_unsent_then_the_successor_sends_with_it() {
    let f = sealed_with("sbx_se7_readmission", Some(ORIGINAL)).await;
    assert_eq!(f.credential.sealed_grant, Some(ORIGINAL));
    let owner = Arc::new(Authority::default());
    let running = start(&f, owner.clone(), true);
    parked(&f).await;
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 0);

    // The owner's callback admits V1; a later callback brings V2 before any
    // claim sends under V1.
    let (v1, v2) = (version(1, 1, 7), version(2, 2, 8));
    owner.grant(&[v1, v2]);
    let settled = await_rows(
        &f.rows(),
        std::slice::from_ref(&f.credential.debt_key),
        "settled",
    )
    .await;
    running.stop().await;
    assert_eq!(owner.observed(), vec![v1, v2, v2]);
    assert_eq!(admitted_grant(&settled[0]), Some("02".repeat(16)));
    assert_eq!(physical_revokes(&f.ledger), 1);
    f.assert_retired().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn foreign_scope_or_stale_grant_leaves_the_debt_parked_unsent() {
    let f = sealed_with("sbx_se7_readmission_refused", Some(ORIGINAL)).await;
    let owner = Arc::new(Authority::default());
    let running = start(&f, owner.clone(), true);
    parked(&f).await;
    let foreign = RetirementAuthorityVersion {
        scope: [9; 32],
        ..version(3, 5, 9)
    };
    let stale = version(4, 0, 6);
    for refused in [foreign, stale] {
        owner.grant(&[refused]);
        // Observation happens under a live claim; its release ends the attempt.
        owner.await_observed(refused).await;
        let row = f.await_debt(|row| row.get("claim").is_none()).await;
        assert_eq!(row.get_str("status").unwrap(), "pending");
        assert_eq!(
            row.get_str("last_error").unwrap(),
            "reauthorization_required"
        );
        assert_eq!(admitted_grant(&row), None);
    }
    running.stop().await;
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 0);
    assert_eq!(f.custody_rows().await, 1);
    f.server.abort();
    f.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sealed_debt_rechecks_the_claim_after_delete() {
    use crate::outbox::credential::{deliver_with_schedule, CredentialFailure};
    use cma_auth::person_access::StoredAccess;
    #[derive(Default)]
    struct Owner(Mutex<Vec<&'static str>>);
    #[async_trait::async_trait]
    impl OwnerTokenSource for Owner {
        async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
            self.0.lock().unwrap().push("owner");
            Ok(None)
        }
        async fn retirement_access(&self, _: &SubjectId) -> Option<StoredAccess> {
            self.0.lock().unwrap().push("access");
            Some(StoredAccess::Absent)
        }
    }

    let f = sealed("sbx_delete_claim").await;
    let DebtPayload::Credentials(targets) = &f.credential.payload else {
        unreachable!()
    };
    let store = f.store.outbox_debts();
    for (before, client) in [(0, "unrecognized"), (1, "client")] {
        let issuer = Arc::new(
            KeyIssuer::new(reqwest::Client::new(), &f.base, "fixture")
                .with_client_retirement(client, "fixture"),
        );
        let owner = Arc::new(Owner::default());
        let effects = super::super::credential_effects(issuer, owner.clone(), false, false);
        let current = || {
            let live = f.ledger.requests.load(Ordering::SeqCst) == before;
            owner
                .0
                .lock()
                .unwrap()
                .push(if live { "claim" } else { "lost" });
            live
        };
        let result = deliver_with_schedule(
            Some(&effects),
            &store,
            &f.credential,
            targets,
            &current,
            Default::default(),
        )
        .await;
        assert!(matches!(result, Err(CredentialFailure::CustodyLost)));
        assert_eq!(f.ledger.requests.load(Ordering::SeqCst), before + 1);
        assert_eq!(
            *owner.0.lock().unwrap(),
            ["claim", "owner", "claim", "access", "claim", "lost"]
        );
    }
    assert_eq!(
        *f.ledger.deletes.lock().unwrap(),
        [(ISSUED.to_owned(), 200)]
    );
    f.server.abort();
    f.database.drop().await.unwrap();
}
