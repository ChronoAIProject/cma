use super::*;
use cma_sandbox_domain::ownership::PROTOCOL_VERSION;
use std::sync::atomic::{AtomicBool, Ordering};

struct Observation {
    token: OwnershipToken,
    binding: [u8; 32],
    confirmed: AtomicBool,
    diagnostics: Mutex<Vec<(u32, Duration)>>,
}

impl CleanupAuthority for Observation {
    fn token(&self) -> &OwnershipToken {
        &self.token
    }

    fn receiver_binding(&self) -> Option<([u8; 32], bool)> {
        Some((self.binding, self.confirmed.load(Ordering::Relaxed)))
    }

    fn report_unconfirmed_cleanup(&self, failures: u32, delay: Duration) {
        self.diagnostics.lock().unwrap().push((failures, delay));
    }
}

fn observation(epoch: u64, binding: &str, confirmed: bool) -> Observation {
    observation_for_agent("agent-a", epoch, binding, confirmed)
}

fn observation_for_agent(agent: &str, epoch: u64, binding: &str, confirmed: bool) -> Observation {
    let mut evidence = [0; 32];
    evidence[..binding.len()].copy_from_slice(binding.as_bytes());
    Observation {
        token: OwnershipToken {
            agent_id: AgentId(agent.into()),
            instance_id: "owner".into(),
            epoch,
            protocol: PROTOCOL_VERSION,
        },
        binding: evidence,
        confirmed: AtomicBool::new(confirmed),
        diagnostics: Mutex::new(Vec::new()),
    }
}

#[tokio::test(start_paused = true)]
async fn observation_capacity_and_expiry_never_discard_inflight_attempts() {
    let pacing = CleanupPacing::new(true, 2);
    let mut authorities = Vec::new();
    for index in 0..4 {
        let authority = observation_for_agent(&format!("agent-{index}"), 1, "binding", false);
        authorities.push(authority);
    }
    let a = pacing.begin(&authorities[0]).unwrap();
    let b = pacing.begin(&authorities[1]).unwrap();
    tokio::time::advance(Duration::from_secs(600)).await;
    assert!(pacing.begin(&authorities[2]).is_none());
    assert!(pacing.deferred(&authorities[0].token.agent_id));
    assert_eq!(
        pacing.deferred_ids(),
        BTreeSet::from([
            authorities[0].token.agent_id.clone(),
            authorities[1].token.agent_id.clone()
        ])
    );
    drop(a);
    drop(b);
    for authority in &authorities[2..] {
        drop(pacing.begin(authority).unwrap());
    }
    let state = pacing.state.lock().unwrap();
    assert!(state.active.is_empty());
    assert_eq!(state.bindings.len(), 2);
    drop(state);
    // Evicted history permits a retry, but cannot finish any ownership handoff.
    assert!(pacing.begin(&authorities[0]).is_some());
}

#[tokio::test(start_paused = true)]
async fn verified_replacement_clears_only_inactive_matching_agent_history() {
    let pacing = CleanupPacing::new(true, 2);
    let a = observation(1, "binding-a", true);
    let b = observation(2, "binding-b", false);
    let active = pacing.begin(&a).unwrap();
    b.confirmed.store(true, Ordering::Relaxed);
    pacing.verified_replacement(&b);
    assert!(pacing.deferred(&a.token.agent_id));
    drop(active);
    pacing.verified_replacement(&b);
    assert!(!pacing.deferred(&a.token.agent_id));
    drop(pacing.begin(&b).unwrap());
    pacing.verified_replacement(&a);
    assert!(
        pacing.begin(&a).is_none(),
        "a delayed older verified binding cannot reset newer failure history"
    );
    pacing.verified_replacement(&observation(3, "binding-c", false));
    assert!(pacing.deferred(&b.token.agent_id));
}

#[tokio::test(start_paused = true)]
async fn changed_confirmed_binding_can_reset_at_the_same_epoch() {
    let pacing = CleanupPacing::new(true, 1);
    let old = observation(5, "old-binding", true);
    drop(pacing.begin(&old).unwrap());
    assert!(pacing.deferred(&old.token.agent_id));

    let unchanged = observation(5, "old-binding", true);
    let older = observation(4, "new-binding", true);
    let unconfirmed = observation(5, "new-binding", false);
    for denied in [&unchanged, &older, &unconfirmed] {
        assert!(!pacing.verified_replacement(denied));
        assert!(pacing.begin(denied).is_none());
        assert!(pacing.deferred(&old.token.agent_id));
    }

    let same_epoch = observation(5, "new-binding", true);
    assert!(pacing.verified_replacement(&same_epoch));
    assert!(!pacing.deferred(&old.token.agent_id));
    assert!(pacing.state.lock().unwrap().bindings.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_acknowledgement_never_clears_a_newer_cleanup_episode() {
    let pacing = CleanupPacing::new(true, 1);
    let newer = observation(5, "retained-binding", true);
    drop(pacing.begin(&newer).unwrap());
    let id = &newer.token.agent_id;
    let remaining = pacing.state.lock().unwrap().schedule.remaining(id);
    assert!(!remaining.is_zero());
    tokio::time::advance(remaining).await;

    let older = observation(4, "retained-binding", true);
    let mut attempt = pacing.begin(&older).unwrap();
    attempt.confirmed();
    drop(attempt);
    assert_eq!(pacing.state.lock().unwrap().bindings[id].epoch, 5);

    let mut attempt = pacing.begin(&newer).unwrap();
    attempt.confirmed();
    drop(attempt);
    assert!(!pacing.state.lock().unwrap().bindings.contains_key(id));
}

#[tokio::test(start_paused = true)]
async fn repeated_same_binding_failures_keep_escalating_across_epochs() {
    let pacing = CleanupPacing::new(true, 2);
    for epoch in 1..=12 {
        let authority = observation(epoch, "binding-a", false);
        drop(pacing.begin(&authority).unwrap());
        let expected = Duration::from_secs((3_u64 << (epoch - 1)).min(60));
        let remaining = pacing
            .state
            .lock()
            .unwrap()
            .schedule
            .remaining(&authority.token.agent_id);
        assert!(remaining >= expected && remaining <= Duration::from_secs(60));
        let diagnostics = authority.diagnostics.lock().unwrap().clone();
        if epoch < 10 {
            assert!(diagnostics.is_empty());
        } else {
            assert_eq!(diagnostics, vec![(epoch as u32, remaining)]);
        }
        tokio::time::advance(remaining).await;
        assert!(pacing.deferred_ids().is_empty());
    }
    assert_eq!(pacing.state.lock().unwrap().bindings.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn epoch_churn_and_unverified_binding_never_reset_an_episode() {
    let pacing = CleanupPacing::new(true, 1);
    drop(pacing.begin(&observation(1, "binding-a", true)).unwrap());
    assert!(pacing.begin(&observation(2, "binding-a", true)).is_none());
    assert!(pacing.begin(&observation(3, "binding-b", false)).is_none());
    let newer = observation(3, "binding-b", true);
    let mut attempt = pacing.begin(&newer).unwrap();
    attempt.confirmed();
    drop(attempt);
    assert!(!pacing.deferred(&newer.token.agent_id));
    assert!(pacing.state.lock().unwrap().bindings.is_empty());
}
