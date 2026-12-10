use super::*;
use crate::store::released_runtimes::{MongoReleasedRuntimes, StoreReleasedRuntime};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::released_runtime::{
    CandidateState, PromotionEvidence, ReleasedLane, ReleasedLaneRecord, ReleasedTransition,
};
use layer3_adapter::StaleReleasedRuntime;

struct Promotion {
    lanes: MongoReleasedRuntimes,
    previous: ReleasedLaneRecord,
    next: ReleasedLaneRecord,
    receipt: ReleasedTransition,
}

struct PromoteAfterValidation {
    cached: Arc<StoreReleasedRuntime>,
    pending: Mutex<Option<Promotion>>,
}

impl std::fmt::Debug for PromoteAfterValidation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PromoteAfterValidation")
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl ReleasedRuntimeSource for PromoteAfterValidation {
    fn snapshot(&self) -> ReleasedRuntime {
        self.cached.snapshot()
    }

    fn require_current(&self, captured: &ReleasedRuntime) -> Result<(), StaleReleasedRuntime> {
        self.cached.require_current(captured)?;
        let promotion = self.pending.lock().unwrap().take();
        if let Some(promotion) = promotion {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async move {
                    let mut session = promotion.lanes.session().await.unwrap();
                    promotion
                        .lanes
                        .record_promotion(
                            &promotion.previous,
                            promotion.next,
                            promotion.receipt,
                            &mut session,
                        )
                        .await
                        .unwrap();
                    session.commit_guarded().await.unwrap();
                });
            });
        }
        Ok(())
    }

    async fn refresh_after_stale(&self) {
        self.cached.refresh_after_stale().await;
    }
}

pub(super) async fn refuses_release_that_advances_after_cached_validation() {
    const DEPLOYMENT: &str = "numbered-home-release-fixture";
    const OBSERVATION: &str = "fixture-lane-promotion";
    let mut fixture = ColdFixture::open(Vec::new(), None).await;
    let database = fixture
        .mongo
        .client
        .database(&fixture.mongo.rows.namespace().db);
    let lanes = MongoReleasedRuntimes::open(&database, DEPLOYMENT);
    lanes.initialize().await.unwrap();
    let first = release(1, 'a');
    let latest = release(2, 'b');
    let at = layer2_core::now_rfc3339();
    let initial =
        ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, first.agent.clone(), &at).unwrap();
    assert_eq!(lanes.bootstrap(initial.clone()).await.unwrap(), initial);
    let following = initial.enable_following().unwrap();
    lanes
        .replace(&initial, following.clone(), None)
        .await
        .unwrap();
    let candidate = following
        .observe(latest.agent.clone(), OBSERVATION.into(), &at)
        .unwrap()
        .settle(OBSERVATION, CandidateState::Ready)
        .unwrap();
    lanes
        .replace(&following, candidate.clone(), None)
        .await
        .unwrap();
    let (promoted, receipt) = candidate
        .promote(
            &PromotionEvidence {
                image: latest.agent.clone(),
                observation_id: OBSERVATION.into(),
                lane_revision: candidate.revision,
            },
            &at,
        )
        .unwrap();
    let cached = Arc::new(
        StoreReleasedRuntime::open(&database, DEPLOYMENT, first.clone(), true)
            .await
            .unwrap()
            .unwrap(),
    );
    let captured = cached.snapshot();
    assert_eq!(captured.agent, first.agent);
    assert_eq!(
        captured.lane_revisions.unwrap().agent,
        initial.active.revision
    );
    fixture.mongo.store = crate::store::open_pointer_fixture_sandbox_store(
        &database,
        first.agent.clone(),
        cached.clone(),
    )
    .await
    .unwrap();
    let source = Arc::new(PromoteAfterValidation {
        cached: cached.clone(),
        pending: Mutex::new(Some(Promotion {
            lanes: lanes.clone(),
            previous: candidate,
            next: promoted.clone(),
            receipt: receipt.clone(),
        })),
    });
    let pools = recording_numbered_pools(&fixture.mongo.store, &[]);
    assert_eq!(
        run_release_create(&fixture, &fixture.context, pools.clone(), source.clone()).await,
        Outcome::RetryScheduled,
    );
    assert!(source.pending.lock().unwrap().is_none());
    assert!(lanes.committed(&receipt).await.unwrap());
    let refused = fixture.read().await;
    assert!(refused.lifecycle.home.is_none());
    assert!(refused.runtime.is_none());
    assert!(pools.claim.lock().unwrap().is_none());
    assert_eq!(*pools.calls.lock().unwrap(), ["select"]);
    assert_eq!(
        lanes.load(ReleasedLane::Agent).await.unwrap().unwrap(),
        promoted
    );

    let current = cached.refresh().await.unwrap();
    assert_eq!(current.agent, latest.agent);
    assert_eq!(
        current.lane_revisions.unwrap().agent,
        promoted.active.revision
    );
    let resumed = resume_release_create(&fixture).await;
    assert_eq!(
        run_release_create(&fixture, &resumed, pools.clone(), source).await,
        Outcome::Published,
    );
    assert_pin(&fixture.read().await, &latest);
    assert_eq!(
        *pools.released_selections.as_ref().unwrap().lock().unwrap(),
        [first.agent, latest.agent],
    );
    let after = lanes.load(ReleasedLane::Agent).await.unwrap().unwrap();
    assert_eq!(after.active, promoted.active);
    assert_eq!(after.admissions, promoted.admissions + 1);
    fixture.mongo.drop_database().await;
}
