use super::*;
use crate::sandbox::agent_worker_tests::context_overlap_fixture;
use layer2_core::sandbox::{AgentStatus, AgentWorkState};

async fn observed_candidate() -> AgentConnectionRecoveryCandidate {
    let (mut agent, _, _, _) = context_overlap_fixture::parents().await;
    agent.status = AgentStatus::Ready;
    agent.ready_at = Some(agent.created_at.clone());
    agent.work = AgentWorkState::settled(agent.created_at.clone());
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(1);
    AgentConnectionRecoveryCandidate::from_agent(&agent).unwrap()
}

fn candidate(
    template: &AgentConnectionRecoveryCandidate,
    index: usize,
) -> AgentConnectionRecoveryCandidate {
    let mut observed = template.clone();
    observed.agent_id = AgentId(format!("agt_maintenance_{index}"));
    observed
}

#[tokio::test(start_paused = true)]
async fn unchanged_maintenance_retries_boundedly_and_changed_authority_is_immediate() {
    let checks = MaintenanceChecks::default();
    let mut candidate = observed_candidate().await;
    assert!(checks.should_check(&candidate, 1));
    assert!(!checks.should_check(&candidate, 1));
    tokio::time::advance(RETRY_INTERVAL - Duration::from_millis(1)).await;
    assert!(!checks.should_check(&candidate, 1));
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(checks.should_check(&candidate, 1));
    candidate.revision += 1;
    assert!(checks.should_check(&candidate, 1));
    candidate.runtime_generation += 1;
    assert!(checks.should_check(&candidate, 1));
    candidate.conversation_id = "replacement".into();
    assert!(checks.should_check(&candidate, 1));
    assert!(checks.should_check(&candidate, 2));
    assert!(!checks.should_check(&candidate, 2));
    // Restart loses only an optimization; it cannot suppress recovery.
    assert!(MaintenanceChecks::default().should_check(&candidate, 2));
}

#[tokio::test(start_paused = true)]
async fn production_shaped_idle_sweeps_reduce_maintenance_admissions() {
    let checks = MaintenanceChecks::default();
    // Production summaries show about 15 eligible maintenance checks per sweep.
    let template = observed_candidate().await;
    let candidates: Vec<_> = (0..15).map(|index| candidate(&template, index)).collect();
    let mut before = 0;
    let mut after = 0;
    for _ in 0..300 {
        for candidate in &candidates {
            before += 1;
            after += usize::from(checks.should_check(candidate, 1));
        }
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    assert_eq!((before, after), (4500, 150));
    println!("maintenance admissions in 300 one-second sweeps: {before} -> {after}");
}

#[tokio::test(start_paused = true)]
async fn bounded_tracking_never_blocks_untracked_agents() {
    let checks = MaintenanceChecks::default();
    let template = observed_candidate().await;
    for index in 0..MAX_TRACKED + 1 {
        assert!(checks.should_check(&candidate(&template, index), 1));
    }
    assert_eq!(checks.0.lock().unwrap().len(), MAX_TRACKED);
    assert!(checks.should_check(&candidate(&template, MAX_TRACKED), 1));
    tokio::time::advance(RETRY_INTERVAL).await;
    assert!(checks.should_check(&candidate(&template, MAX_TRACKED), 1));
    assert_eq!(checks.0.lock().unwrap().len(), 1);
}
