use super::preclose::mongo::SealedFixture;
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::outbox::home::{
    HomeRelease, HomeReleaseFailure, HomeRetirementAuthority, RecoveredHome,
};
use crate::outbox::worker::{OutboxDependencies, OutboxWorker};
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::store::outbox_debts::{AttemptError, ClaimToken, DebtCandidate, HomeReleaseTarget};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::{sandbox_shard_id, CompensationDebtKind};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{DateTime, Document};
use serde_json::{json, Value};
use std::sync::atomic::AtomicUsize;
use tokio::sync::{watch, Notify};
use tokio::time::timeout;

#[path = "../binding_authority_api.rs"]
mod api;
mod credential_hold;
#[path = "../binding_authority_fixture.rs"]
#[allow(dead_code)] // The binding tests also use in-flight mutation helpers.
mod fixture;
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
    LostDeleteReply,
}

async fn exercise_provider(case: ProviderCase) {
    let fixture = SealedFixture::open("provider_finality").await;
    let mut parent = fixture.parent.clone();
    let provider = RecordingRetirementProvider::new(&mut parent).await;
    let native = &provider.native;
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
    let effect = home.effect_key("release", &home.debt_key).unwrap();
    let before_delete = |state: &api::ApiState| {
        state
            .calls
            .iter()
            .skip(before)
            .filter(|(method, _)| method == "DELETE")
            .map(|(_, path)| path.clone())
            .collect::<Vec<_>>()
    };
    match case {
        ProviderCase::ReplacedMember | ProviderCase::TerminatingMember => {
            let observation = match case {
                ProviderCase::ReplacedMember => NativeRetirementObservation::Replacement,
                _ => NativeRetirementObservation::OriginalTerminating,
            };
            provider.set_observation(observation);
            assert!(crate::sandbox::home::settle_retiring_native_home(
                native.adapter.as_ref(),
                &parent.id,
                &attachment,
                &effect
            )
            .await
            .is_err());
            let state = native.api.state.lock().unwrap();
            assert!(before_delete(&state).is_empty());
            assert!(state.rows.contains_key(api::POD));
            assert!(state.rows.contains_key(api::VOLUME));
            drop(state);
            provider.set_observation(NativeRetirementObservation::OriginalPresent);
        }
        ProviderCase::ObservedAbsence => {
            provider.set_observation(NativeRetirementObservation::OriginalAbsent);
        }
        ProviderCase::LostDeleteReply => native.api.state.lock().unwrap().lose_member_delete = true,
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
    let original = match &home.payload {
        crate::store::outbox_debts::DebtPayload::Home(home) => {
            HomeReleaseTarget::Confirmed(home.clone())
        }
        _ => panic!("native fixture must persist a confirmed home"),
    };
    let authority = Arc::new(FixtureHomeAuthority {
        debt_key: home.debt_key.clone(),
        original,
        retained: Mutex::new(None),
    });
    let routing = DispatchRouting::fixture();
    let retirement_wake = Arc::new(Notify::new());
    let (shutdown, shutdown_rx) = watch::channel(false);
    let worker = OutboxWorker::spawn(
        OutboxDependencies {
            store: outbox.clone(),
            routing,
            wake: Arc::new(Notify::new()),
            retirement_wake: retirement_wake.clone(),
            activity: crate::worker_supervision::Workers::new().get("sandboxes"),
            credentials: None,
            channels: None,
            home_release: HomeRelease::new(provider.adapter(), authority.clone()),
        },
        shutdown_rx,
    );
    let wake = timeout(Duration::from_secs(25), retirement_wake.notified()).await;
    shutdown.send(true).unwrap();
    timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    wake.expect("physical finality must settle the original debt and wake the parent");
    let settled = fixture.snapshot().await;
    let [paid] = settled.debts.as_slice() else {
        panic!("one original home debt must survive retry");
    };
    assert_eq!(paid.get_str("_id").unwrap(), home.debt_key);
    assert_eq!(paid.get_str("status").unwrap(), "settled");
    assert!(!paid
        .get_document("settlement")
        .unwrap()
        .get_str("evidence_id")
        .unwrap()
        .is_empty());
    if matches!(case, ProviderCase::LostDeleteReply) {
        assert!(paid.get_i64("attempts").unwrap() > 1);
    }
    assert!(authority.retained.lock().unwrap().is_some());
    {
        let state = native.api.state.lock().unwrap();
        let expected_deletes = if matches!(case, ProviderCase::ObservedAbsence) {
            Vec::new()
        } else {
            vec![native.claim_path.clone(), api::MEMBER.into()]
        };
        assert_eq!(before_delete(&state), expected_deletes);
        for path in [
            native.claim_path.as_str(),
            api::MEMBER,
            api::POD,
            api::VOLUME,
        ] {
            assert!(!state.rows.contains_key(path));
        }
        let observations = &state.calls[before..];
        let last_get = |path: &str| {
            observations
                .iter()
                .rposition(|(method, observed)| method == "GET" && observed == path)
                .unwrap_or_else(|| panic!("missing final provider read for {path}"))
        };
        let volumes = api::VOLUME.rsplit_once('/').unwrap().0;
        let pvc_proof = last_get(volumes);
        for path in [native.claim_path.as_str(), api::MEMBER, api::POD] {
            assert!(last_get(path) < pvc_proof, "PVC proof preceded {path}");
        }
    }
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
