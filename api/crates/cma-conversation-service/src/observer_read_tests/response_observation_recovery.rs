use super::*;
use crate::sandbox::agent_observation::*;
use std::sync::atomic::AtomicBool;

struct PlacementFacts {
    store: Arc<InMemorySandboxStore>,
    moved: AtomicBool,
    fail_fresh: AtomicBool,
    moved_refresh: AtomicBool,
}

#[async_trait]
impl AgentObservationStore for PlacementFacts {
    fn ready(&self) -> bool {
        true
    }
    async fn source_generation(&self, agent: &Agent) -> Result<Option<Vec<u8>>, SandboxStoreError> {
        Ok(Some(serde_json::to_vec(agent).unwrap()))
    }
    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError> {
        if self.fail_fresh.load(Ordering::SeqCst) {
            return Err(AgentReadError::Unavailable(
                "read observation: cohort unavailable".into(),
            ));
        }
        if self.moved.load(Ordering::SeqCst) {
            return Ok(tokens
                .iter()
                .map(|_| {
                    Err(AgentReadError::Unavailable(
                        "read observation: native placement changed; reconnect".into(),
                    ))
                })
                .collect());
        }
        let mut out = Vec::new();
        for token in tokens {
            out.push(
                self.store
                    .resource_access_snapshot(&ResourceTarget::Agent {
                        agent_id: token.agent_id.clone(),
                    })
                    .await
                    .map_err(|e| AgentReadError::Access(e.into())),
            );
        }
        Ok(out)
    }
    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
        let snapshots = if self.moved_refresh.load(Ordering::SeqCst) {
            tokens
                .iter()
                .map(|_| {
                    Err(AgentReadError::Unavailable(
                        "read observation: native placement changed; reconnect".into(),
                    ))
                })
                .collect()
        } else {
            self.fresh(tokens).await?
        };
        Ok(tokens
            .iter()
            .cloned()
            .zip(snapshots)
            .map(|(token, snapshot)| AgentObservationRefresh {
                token,
                until: tokio::time::Instant::now() + Duration::from_secs(15),
                snapshot: Some(snapshot),
            })
            .collect())
    }
}

async fn observed_pair() -> (
    Arc<AgentReadService>,
    Arc<ResourceAccessService>,
    ResourceSelector,
    crate::resource_access::ResourceShare,
    Arc<PlacementFacts>,
    Arc<AgentObservationAuthority>,
    AgentEventStreamAuthorization,
    AgentEventStreamAuthorization,
    AgentObservationSubscription,
    AgentObservationSubscription,
) {
    let (store, _, access, selector) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let agent = history(&store).await;
    let share = access
        .change_share(
            &context("owner"),
            Some("request-credential"),
            create(&selector, "placement"),
        )
        .await
        .unwrap()
        .share;
    let access = Arc::new(access);
    let reads = service(store.clone()).with_resource_access(access.clone());
    let facts = Arc::new(PlacementFacts {
        store: store.clone(),
        moved: AtomicBool::new(false),
        fail_fresh: AtomicBool::new(false),
        moved_refresh: AtomicBool::new(false),
    });
    let observer = AgentObservationService::new(reads.clone(), facts.clone());
    let reads = reads.with_observation(observer);
    let mut owner = reads
        .authorize_event_stream(&context("owner"), None, &agent.id)
        .await
        .unwrap();
    let mut recipient = reads
        .authorize_event_stream(&context("recipient"), Some("request-credential"), &agent.id)
        .await
        .unwrap();
    let custody = AgentObservationAuthority::new(
        AgentObservationToken {
            agent_id: agent.id.clone(),
            created_at: agent.created_at.clone(),
            instance_id: "replica-a".into(),
            epoch: 1,
        },
        tokio::time::Instant::now() + Duration::from_secs(15),
    );
    let (owner_sub, recipient_sub) = observation_scope(custody.clone(), async {
        (
            reads.observe_event_stream(&mut owner).unwrap().unwrap(),
            reads.observe_event_stream(&mut recipient).unwrap().unwrap(),
        )
    })
    .await;
    (
        reads,
        access,
        selector,
        share,
        facts,
        custody,
        owner,
        recipient,
        owner_sub,
        recipient_sub,
    )
}

#[tokio::test]
async fn moved_native_owner_termination_marks_custody_lost_while_revocation_does_not() {
    let (
        reads,
        access,
        selector,
        share,
        facts,
        custody,
        owner,
        recipient,
        owner_sub,
        recipient_sub,
    ) = observed_pair().await;

    // Revoking recipient share terminates only recipient; custody is NOT lost.
    access
        .change_share(&context("owner"), None, revoke(&selector, &share))
        .await
        .unwrap();
    assert!(reads.validate_event_stream(&recipient).await.is_err());
    assert!(!recipient_sub.current());
    assert!(!recipient_sub.custody_lost());
    assert!(owner_sub.current() && !owner_sub.custody_lost());

    // Placement change revokes lane custody so personal durable recovery can engage.
    facts.moved.store(true, Ordering::SeqCst);
    assert!(matches!(
        reads.validate_event_stream(&owner).await,
        Err(AgentReadError::Unavailable(_))
    ));
    assert!(!owner_sub.current());
    assert!(owner_sub.custody_lost());
    assert!(!custody.current());
}

#[tokio::test]
async fn release_recheck_preserves_the_first_denial_without_revoking_custody() {
    let (
        reads,
        access,
        selector,
        share,
        _facts,
        custody,
        owner,
        recipient,
        owner_sub,
        recipient_sub,
    ) = observed_pair().await;
    access
        .change_share(&context("owner"), None, revoke(&selector, &share))
        .await
        .unwrap();
    let denied = reads.validate_event_stream(&recipient).await.unwrap_err();
    assert!(!matches!(denied, AgentReadError::Unavailable(_)));
    assert_eq!(reads.validate_event_stream(&recipient).await, Err(denied));
    assert!(!recipient_sub.current());
    assert!(!recipient_sub.custody_lost());
    assert!(custody.current() && owner_sub.current());
    reads.validate_event_stream(&owner).await.unwrap();
}

#[tokio::test]
async fn release_cohort_error_revokes_custody_so_durable_recovery_can_engage() {
    let (reads, _, _, _, facts, custody, owner, _, owner_sub, _) = observed_pair().await;
    facts.fail_fresh.store(true, Ordering::SeqCst);
    assert!(matches!(
        reads.validate_event_stream(&owner).await,
        Err(AgentReadError::Unavailable(_))
    ));
    assert!(!owner_sub.current());
    assert!(owner_sub.custody_lost());
    assert!(!custody.current());
}

#[tokio::test]
async fn periodic_unavailable_snapshot_revokes_custody_and_wakes_subscribers() {
    let (
        reads,
        access,
        selector,
        share,
        facts,
        custody,
        _,
        recipient,
        mut owner_sub,
        recipient_sub,
    ) = observed_pair().await;

    // Terminate recipient with a policy revocation first so we verify fail() does
    // not overwrite an already-terminal subscriber's policy decision.
    access
        .change_share(&context("owner"), None, revoke(&selector, &share))
        .await
        .unwrap();
    assert!(reads.validate_event_stream(&recipient).await.is_err());
    assert!(!recipient_sub.custody_lost());

    facts.moved_refresh.store(true, Ordering::SeqCst);
    let wake = tokio::time::timeout(Duration::from_secs(4), owner_sub.changed())
        .await
        .expect("periodic unavailable snapshot must wake waiting subscriber");
    assert!(matches!(wake, Err(AgentReadError::Unavailable(_))));
    assert!(!owner_sub.current());
    assert!(owner_sub.custody_lost());
    assert!(!custody.current());
}
