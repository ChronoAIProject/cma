use cma_sandbox_ops::agent_scheduler_claim_retry::ClaimRetries;
use cma_sandbox_ops::scheduler_retry_rules::*;
use layer2_core::{AgentId, SandboxId, agent_ownership::ScopedCandidate};
use std::collections::BTreeSet;
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

fn fixture_candidate(id: AgentId, placement_revision: u64) -> ScopedCandidate<AgentId> {
    let sandbox_id = SandboxId("sandbox-test".into());
    ScopedCandidate {
        id,
        shard_id: layer2_core::sandbox_shard_id(sandbox_id.as_str()),
        sandbox_id,
        placement_revision,
    }
}

#[test]
fn scheduler_retry_admission_rule() {
    assert!(scheduler_retry_admission(None, 4, 1023));
    assert!(!scheduler_retry_admission(None, 4, 1024));
    assert!(!scheduler_retry_admission(Some(5), 4, 1023));
    assert!(!scheduler_retry_admission(Some(4), 4, 1024));
    assert!(scheduler_retry_admission(Some(4), 5, 1024));
}

#[test]
fn scheduler_retry_delay_rule() {
    assert_eq!(scheduler_retry_delay(0), 100);
    assert_eq!(scheduler_retry_delay(150), 250);
    assert_eq!(scheduler_retry_delay(151), 100);
    assert_eq!(scheduler_retry_delay(255), 204);
}

#[test]
fn scheduler_retry_reap_rule() {
    assert!(scheduler_retry_reap(Some((4, false)), 4));
    assert!(!scheduler_retry_reap(Some((4, true)), 4));
    assert!(!scheduler_retry_reap(Some((5, false)), 4));
    assert!(!scheduler_retry_reap(None, 4));
}

#[test]
fn scheduler_diagnostics_emit_only_the_supplied_projection() {
    use cma_sandbox_ops::lifecycle_failure::{LifecycleAttempt, Phase};
    use cma_sandbox_ops::sandbox::agent_scheduler_diagnostics::*;
    use layer2_core::AgentId;
    use std::{
        io::Write,
        sync::{Arc, Mutex},
        time::Duration,
    };
    use tokio::time::Instant;
    use uuid::Uuid;

    #[derive(Clone, Default)]
    struct Recorded(Arc<Mutex<Vec<u8>>>);
    impl Write for Recorded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let output = Recorded::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    let agent = AgentId("synthetic-private-agent-identity".into());
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent));
    let hint = Uuid::from_u128(7);
    tracing::subscriber::with_default(subscriber, || {
        let caller = tracing::error_span!("synthetic-caller", secret = "synthetic-caller-secret");
        let _span = caller.enter();
        failed(&attempt.terminated(true));
        discovered(
            &attempt,
            Duration::from_millis(8),
            Some(2),
            Some((hint, Duration::from_millis(4))),
        );
        slot_started(&attempt, Duration::from_millis(5), Some(hint));
        slot_released(&attempt, "done", "submitted", Some(hint));
        claim_retry_started(&attempt, hint, Instant::now());
    });
    let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    for field in [
        "agent lifecycle task failed",
        "discovery_ms=8",
        "rediscovery_wait_ms=4",
        "queue_ms=5",
        "outcome=",
        "failed_attempt_id=",
        "agent_hash=",
    ] {
        assert!(text.contains(field), "{text}");
    }
    assert!(!text.contains(agent.as_str()));
    assert!(!text.contains("synthetic-caller-secret"));
}

#[tokio::test(start_paused = true)]
async fn workspace_wait_claim_retry_keeps_spent_revision_when_the_table_is_full() {
    let first = AgentId("agt_first".into());
    let extra = AgentId("agt_extra".into());
    let mut retries = ClaimRetries::default();
    retries.submit(&fixture_candidate(first.clone(), 1), 7, Uuid::nil());
    tokio::time::advance(Duration::from_millis(100)).await;
    let (id, retry) = retries.take_due().unwrap();
    assert_eq!((id, retry.revision), (first.clone(), 7));

    for index in 1..MAX_RETAINED {
        retries.submit(
            &fixture_candidate(AgentId(format!("agt_{index}")), 1),
            7,
            Uuid::nil(),
        );
    }
    retries.submit(&fixture_candidate(extra.clone(), 1), 7, Uuid::nil());
    assert!(!retries.pending(&extra));

    // The ordinary sweep rediscovers the first Agent and exhausts its
    // claim again. It still cannot schedule another retry at revision 7.
    retries.submit(&fixture_candidate(first.clone(), 1), 7, Uuid::nil());
    assert!(!retries.pending(&first));

    retries.finish(&first);
    retries.submit(&fixture_candidate(extra.clone(), 1), 7, Uuid::nil());
    assert!(retries.pending(&extra));
}

#[test]
fn scheduler_retry_due_rule() {
    assert!(scheduler_retry_due(true, false));
    assert!(!scheduler_retry_due(true, true));
    assert!(!scheduler_retry_due(false, false));
}

#[test]
fn scheduler_retry_reap_start_rule() {
    assert!(scheduler_retry_reap_start(false, 1024, false));
    assert!(!scheduler_retry_reap_start(true, 1024, false));
    assert!(!scheduler_retry_reap_start(false, 1024, true));
    assert!(!scheduler_retry_reap_start(false, 1023, false));
}

#[tokio::test(start_paused = true)]
async fn retry_table_keeps_exact_due_and_reap_edges() {
    let mut retries = ClaimRetries::default();
    let agent = |index| AgentId(format!("agt_{index:04}"));
    let started = Instant::now();
    for index in (0..1024).rev() {
        retries.submit(&fixture_candidate(agent(index), 1), 7, Uuid::nil());
    }
    assert_eq!(retries.next(), Some(started + Duration::from_millis(100)));
    tokio::time::advance(Duration::from_millis(99)).await;
    assert!(retries.take_due().is_none());
    tokio::time::advance(Duration::from_millis(1)).await;
    for index in 0..18 {
        let (id, retry) = retries.take_due().unwrap();
        assert_eq!(id, agent(index));
        assert_eq!(retry.revision, 7);
    }
    let reaped_at = Instant::now();
    let mut spent = retries.spent_batch(&BTreeSet::from([agent(0)]), reaped_at);
    assert_eq!(
        spent.iter().map(|row| row.id().clone()).collect::<Vec<_>>(),
        (1..=16).map(agent).collect::<Vec<_>>()
    );
    assert!(spent.iter().all(|row| row.revision() == 7));
    assert!(retries.spent_batch(&BTreeSet::new(), reaped_at).is_empty());

    retries.submit(&fixture_candidate(agent(1), 1), 8, Uuid::nil());
    retries.finish_reap(spent.drain(..2).collect());
    assert!(
        retries.pending(&agent(1)),
        "the new pending revision remains"
    );
    retries.submit(&fixture_candidate(agent(2), 1), 7, Uuid::nil());
    assert!(
        retries.pending(&agent(2)),
        "the exact spent revision was removed"
    );
    retries.reap_completed();
    assert!(
        retries
            .spent_batch(&BTreeSet::new(), reaped_at + Duration::from_millis(4_999))
            .is_empty()
    );
    let wrapped = retries.spent_batch(&BTreeSet::new(), reaped_at + Duration::from_secs(5));
    assert_eq!(
        wrapped
            .iter()
            .map(|row| row.id().clone())
            .collect::<Vec<_>>(),
        [
            agent(17),
            agent(0),
            agent(3),
            agent(4),
            agent(5),
            agent(6),
            agent(7),
            agent(8),
            agent(9),
            agent(10),
            agent(11),
            agent(12),
            agent(13),
            agent(14),
            agent(15),
            agent(16)
        ]
    );
    retries.clear();
    assert!(!retries.pending(&agent(1)));
    assert!(retries.next().is_none());
    assert!(retries.take_due().is_none());
}

#[test]
fn scheduler_retry_reap_selection_rule() {
    let rows = [(true, false), (false, false), (false, true), (false, false)];
    assert_eq!(scheduler_retry_reap_selection(&rows), vec![1, 3]);
    let rows = [(false, false); 17];
    assert_eq!(
        scheduler_retry_reap_selection(&rows),
        (0..16).collect::<Vec<_>>()
    );
    assert!(scheduler_retry_reap_selection(&[]).is_empty());
}
