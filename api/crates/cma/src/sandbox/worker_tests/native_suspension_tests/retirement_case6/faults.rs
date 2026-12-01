use super::preclose::mongo::SealedFixture;
use super::*;
use crate::outbox::home::tests::settle_claimed_home;
use crate::outbox::home::{
    HomeRelease, HomeReleaseFailure, HomeRetirementAuthority, RecoveredHome,
};
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimOutcome, ClaimToken, DebtCandidate, DebtPayload,
    HomeReleaseTarget, WriteDisposition,
};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{DateTime, Document};
use serde_json::{json, Value};
use std::sync::atomic::AtomicUsize;

#[path = "../binding_authority_api.rs"]
mod api;
mod credential_hold;
#[path = "../binding_authority_fixture.rs"]
#[allow(dead_code)] // The binding tests also use in-flight mutation helpers.
mod fixture;
mod provider_trace;
#[path = "../binding_authority_transport.rs"]
#[allow(dead_code)] // The binding tests also drive a synthetic replacement boot.
mod transport;

pub(crate) enum NativeRetirementObservation {
    OriginalPresent,
    OriginalTerminating,
    OriginalAbsent,
    Replacement,
}

pub(crate) struct RecordingRetirementProvider {
    native: fixture::NativeFixture,
    original: [(String, Value); 4],
}

impl RecordingRetirementProvider {
    pub(crate) async fn new(parent: &mut Sandbox) -> Self {
        let native = fixture::NativeFixture::new(parent).await;
        let original = {
            let mut state = native.api.state.lock().unwrap();
            state.before_delete = Some(Box::new(|| Box::pin(std::future::ready(()))));
            [
                native.claim_path.as_str(),
                api::MEMBER,
                api::POD,
                api::VOLUME,
            ]
            .map(|path| (path.to_owned(), state.rows[path].clone()))
        };
        Self { native, original }
    }

    pub(crate) fn adapter(&self) -> Arc<dyn SandboxAdapter> {
        self.native.adapter.clone()
    }

    pub(crate) fn home_release(&self, debt: &DebtCandidate) -> HomeRelease {
        let DebtPayload::Home(original) = &debt.payload else {
            panic!("the recording provider requires an exact confirmed home");
        };
        HomeRelease::new(
            self.adapter(),
            Arc::new(FixtureHomeAuthority {
                debt_key: debt.debt_key.clone(),
                original: HomeReleaseTarget::Confirmed(original.clone()),
                retained: Mutex::new(None),
            }),
        )
    }

    pub(crate) fn set_observation(&self, observation: NativeRetirementObservation) {
        use NativeRetirementObservation::*;

        let mut state = self.native.api.state.lock().unwrap();
        for (path, original) in &self.original {
            let mut row = original.clone();
            match observation {
                OriginalAbsent => {
                    state.rows.remove(path);
                    continue;
                }
                OriginalTerminating if path == &self.native.claim_path => {
                    // Claim removal can precede controller collection of its member and Pod.
                    state.rows.remove(path);
                    continue;
                }
                OriginalTerminating if matches!(path.as_str(), api::MEMBER | api::POD) => {
                    row["metadata"]["deletionTimestamp"] = json!("2026-10-14T00:00:00Z");
                }
                Replacement if path == api::MEMBER => {
                    row["metadata"]["uid"] = json!("fixture-replacement");
                }
                _ => {}
            }
            state.rows.insert(path.clone(), row);
        }
    }
}

pub(super) async fn exercise_refused_finality() {
    for case in [
        ProviderCase::ReplacedMember,
        ProviderCase::TerminatingMember,
        ProviderCase::ObservedAbsence,
        ProviderCase::RetainedPod,
        ProviderCase::LostDeleteReply,
    ] {
        Box::pin(exercise_provider(case)).await;
    }
    Box::pin(credential_hold::exercise_credential_hold()).await;
}

#[derive(Clone, Copy)]
enum ProviderCase {
    ReplacedMember,
    TerminatingMember,
    ObservedAbsence,
    RetainedPod,
    LostDeleteReply,
}

async fn exercise_provider(case: ProviderCase) {
    let fixture = SealedFixture::open("provider_finality").await;
    let mut parent = fixture.parent.clone();
    let provider = RecordingRetirementProvider::new(&mut parent).await;
    let native = &provider.native;
    parent.revision += 1;
    fixture
        .store
        .save_sandbox(fixture.parent.revision, parent)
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
    let now = DateTime::now().timestamp_millis();
    assert_retirement_pending(&fixture, &target, now).await;
    let home = due_home(&fixture, now).await;
    let release = provider.home_release(&home);
    match case {
        ProviderCase::ReplacedMember => {
            provider.set_observation(NativeRetirementObservation::Replacement);
        }
        ProviderCase::TerminatingMember => {
            provider.set_observation(NativeRetirementObservation::OriginalTerminating);
        }
        ProviderCase::ObservedAbsence | ProviderCase::RetainedPod => {
            provider.set_observation(NativeRetirementObservation::OriginalAbsent);
            if matches!(case, ProviderCase::RetainedPod) {
                let (_, pod) = provider
                    .original
                    .iter()
                    .find(|(path, _)| path == api::POD)
                    .unwrap();
                native
                    .api
                    .state
                    .lock()
                    .unwrap()
                    .rows
                    .insert(api::POD.into(), pod.clone());
            }
        }
        ProviderCase::LostDeleteReply => {
            provider.set_observation(NativeRetirementObservation::OriginalPresent);
            native.api.state.lock().unwrap().lose_member_delete = true;
        }
    }
    let before_attempt = native.api.state.lock().unwrap().rows.clone();
    let (first_claim, first_result, now) = attempt_home(&fixture, &release, &home).await;
    let (claim, result, successful_start, attempts, finished_at) = match case {
        ProviderCase::ObservedAbsence => (first_claim, first_result, before, 1, now),
        _ => {
            let retry_at = now + 1_000;
            let (failed_result, status) = match first_result {
                Err(HomeReleaseFailure::Permanent(error))
                    if matches!(case, ProviderCase::ReplacedMember) =>
                {
                    assert_eq!(error, AttemptError::AuthorityMismatch);
                    (
                        AttemptResult::DeadLetter { error },
                        OutboxStatus::DeadLetter,
                    )
                }
                Err(HomeReleaseFailure::Retry(error))
                    if !matches!(case, ProviderCase::ReplacedMember) =>
                {
                    assert_eq!(error, AttemptError::Unavailable);
                    (
                        AttemptResult::Retry {
                            next_attempt_at_ms: retry_at,
                            error,
                        },
                        OutboxStatus::Pending,
                    )
                }
                other => {
                    panic!("first attempt must record the expected provider refusal: {other:?}")
                }
            };
            let outbox = fixture.store.outbox_debts();
            assert_eq!(
                outbox
                    .finish_claim(&first_claim, failed_result, now)
                    .await
                    .unwrap(),
                WriteDisposition::Applied(status)
            );
            assert_retirement_pending(&fixture, &target, now).await;
            let held = fixture.snapshot().await;
            assert_eq!(held.parent, sealed.parent);
            let [pending] = held.debts.as_slice() else {
                panic!("one original home debt must survive the first attempt");
            };
            assert_eq!(pending.get_str("_id").unwrap(), home.debt_key);
            assert_eq!(pending.get_str("status").unwrap(), status.as_str());
            assert_eq!(pending.get_i64("attempts").unwrap(), 1);
            assert!(pending.get_document("settlement").is_err());
            {
                let state = native.api.state.lock().unwrap();
                let deletes: Vec<_> = state.calls[before..]
                    .iter()
                    .filter_map(|(method, path)| (method == "DELETE").then_some(path.as_str()))
                    .collect();
                if matches!(case, ProviderCase::LostDeleteReply) {
                    assert_eq!(deletes, [native.claim_path.as_str(), api::MEMBER]);
                    assert!(!state.lose_member_delete);
                    assert!(provider
                        .original
                        .iter()
                        .all(|(path, _)| !state.rows.contains_key(path)));
                } else {
                    assert!(deletes.is_empty());
                    assert_eq!(state.rows, before_attempt);
                    if matches!(case, ProviderCase::RetainedPod) {
                        let pods = api::POD.rsplit_once('/').unwrap().0;
                        let volumes = api::VOLUME.rsplit_once('/').unwrap().0;
                        assert!(state.calls[before..]
                            .iter()
                            .any(|(method, path)| method == "GET" && path == pods));
                        assert!(!state.calls[before..]
                            .iter()
                            .any(|(method, path)| method == "GET" && path == volumes));
                    }
                }
            }
            if matches!(
                case,
                ProviderCase::ReplacedMember | ProviderCase::TerminatingMember
            ) {
                fixture.database.drop().await.unwrap();
                return;
            }
            if matches!(case, ProviderCase::RetainedPod) {
                let removed = native.api.state.lock().unwrap().rows.remove(api::POD);
                assert!(removed.is_some());
            }
            let after_failed_attempt = native.api.state.lock().unwrap().calls.len();
            let retry = due_home(&fixture, retry_at).await;
            assert_eq!(retry.debt_key, home.debt_key);
            assert_eq!(retry.payload, home.payload);
            let (claim, result, retry_now) = attempt_home(&fixture, &release, &retry).await;
            (claim, result, after_failed_attempt, 2, retry_now)
        }
    };
    let result = result.expect("fresh provider absence must settle the original debt");
    let AttemptResult::Settled { evidence_id } = &result else {
        panic!("confirmed native home must return exact finality");
    };
    let evidence_id = evidence_id.clone();
    assert!(!evidence_id.is_empty());
    assert_eq!(
        fixture
            .store
            .outbox_debts()
            .finish_claim(&claim, result, finished_at)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let settled = fixture.snapshot().await;
    let [paid] = settled.debts.as_slice() else {
        panic!("one original home debt must survive settlement");
    };
    assert_eq!(paid.get_str("_id").unwrap(), home.debt_key);
    assert_eq!(paid.get_i64("attempts").unwrap(), attempts);
    assert_eq!(paid.get_str("status").unwrap(), "settled");
    assert_eq!(
        paid.get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        evidence_id,
    );
    assert_final_provider_reads(&provider, successful_start);

    let published = fixture
        .store
        .publish_retirement(&target, finished_at, Duration::from_secs(60))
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

async fn assert_retirement_pending(fixture: &SealedFixture, target: &RetireTarget<'_>, now: i64) {
    assert_eq!(
        fixture
            .store
            .publish_retirement(target, now, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        fixture
            .store
            .get_sandbox(&fixture.parent.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Retiring
    );
}

async fn due_home(fixture: &SealedFixture, now: i64) -> DebtCandidate {
    let due = fixture
        .store
        .outbox_debts()
        .due_in(&[sandbox_shard_id(fixture.parent.id.as_str())], now, 2)
        .await
        .unwrap();
    let [home]: [DebtCandidate; 1] = due.try_into().unwrap();
    assert_eq!(home.kind, CompensationDebtKind::HomeStorageRelease);
    home
}

async fn attempt_home(
    fixture: &SealedFixture,
    release: &HomeRelease,
    home: &DebtCandidate,
) -> (ClaimToken, Result<AttemptResult, HomeReleaseFailure>, i64) {
    let outbox = fixture.store.outbox_debts();
    let claim = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let now = DateTime::now().timestamp_millis();
            if now >= home.next_attempt_at_ms {
                match outbox
                    .claim_in(home, "fixture-home-worker", now, now + 60_000)
                    .await
                    .unwrap()
                {
                    ClaimOutcome::Claimed(claim) => return claim,
                    ClaimOutcome::Superseded => {}
                    ClaimOutcome::Isolated(error) => {
                        panic!("original home was isolated: {error:?}")
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("MongoDB must grant the original home claim within the deadline");
    let result = settle_claimed_home(release, home, &claim, &|| true).await;
    (claim, result, DateTime::now().timestamp_millis())
}

fn assert_final_provider_reads(provider: &RecordingRetirementProvider, start: usize) {
    let state = provider.native.api.state.lock().unwrap();
    assert!(provider
        .original
        .iter()
        .all(|(path, _)| !state.rows.contains_key(path)));
    let calls = &state.calls[start..];
    assert!(calls.iter().all(|(method, _)| method == "GET"));
    let members = api::MEMBER.rsplit_once('/').unwrap().0;
    let pods = api::POD.rsplit_once('/').unwrap().0;
    let volumes = api::VOLUME.rsplit_once('/').unwrap().0;
    // This final contiguous sequence starts with the exact allocation lookup.
    // The earlier planning reads cannot fill in a missing final observation.
    let final_reads = [
        provider.native.claim_path.as_str(),
        api::MEMBER,
        api::VOLUME,
        pods,
        api::POD,
        members,
        pods,
        volumes,
    ];
    let observed: Vec<_> = calls.iter().map(|(_, path)| path.as_str()).collect();
    assert!(
        observed.ends_with(&final_reads),
        "incomplete fresh observations before the PVC census: {observed:?}"
    );
}

struct FixtureHomeAuthority {
    debt_key: String,
    original: HomeReleaseTarget,
    retained: Mutex<Option<(String, NativePoolCleanup)>>,
}

#[async_trait::async_trait]
impl HomeRetirementAuthority for FixtureHomeAuthority {
    async fn fence_allocator(
        &self,
        debt: &DebtCandidate,
        target: &HomeReleaseTarget,
        effect: &str,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), HomeReleaseFailure> {
        if !current() {
            return Err(HomeReleaseFailure::CustodyLost);
        }
        if debt.debt_key != self.debt_key || target != &self.original || effect.is_empty() {
            return Err(HomeReleaseFailure::Permanent(
                AttemptError::AuthorityMismatch,
            ));
        }
        Ok(())
    }

    async fn recover_migrated(
        &self,
        _: &DebtCandidate,
        _: &Document,
    ) -> Result<RecoveredHome, HomeReleaseFailure> {
        Err(HomeReleaseFailure::Permanent(
            AttemptError::AuthorityMismatch,
        ))
    }

    async fn checkpoint_cleanup(
        &self,
        claim: &ClaimToken,
        effect: &str,
        prior: &NativePoolCleanup,
        observed: &NativePoolCleanup,
    ) -> Result<NativePoolCleanup, HomeReleaseFailure> {
        if claim.debt_key != self.debt_key || prior.request != observed.request {
            return Err(HomeReleaseFailure::Permanent(
                AttemptError::AuthorityMismatch,
            ));
        }
        let mut state = self.retained.lock().unwrap();
        if let Some((stored_effect, stored_plan)) = state.as_ref() {
            if stored_effect != effect {
                return Err(HomeReleaseFailure::Permanent(
                    AttemptError::AuthorityMismatch,
                ));
            }
            if prior != stored_plan {
                return Ok(stored_plan.clone());
            }
        }
        *state = Some((effect.into(), observed.clone()));
        Ok(observed.clone())
    }
}
