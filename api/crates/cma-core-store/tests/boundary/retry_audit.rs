use std::time::{Duration, Instant};

use cma_core_store::agent_worker_transaction::retry_audit::{
    rules::{oldest_audit, MAX_AUDITS},
    RetryAudits,
};
use layer2_core::{sandbox::Agent, AgentId};

const HOUR: Duration = Duration::from_secs(60 * 60);

fn numbered(base: &Agent, number: usize) -> Agent {
    let mut agent = base.clone();
    agent.id = AgentId(format!("agt_{number}"));
    agent
}

#[test]
fn only_a_fresh_audit_of_the_same_incarnation_counts() {
    let agent = super::retained_decisions::agent();
    let audits = RetryAudits::default();
    assert!(!audits.recent(&agent));
    audits.record(&agent, Instant::now() - (HOUR - Duration::from_secs(30)));
    assert!(audits.recent(&agent));
    let mut other = agent.clone();
    other.creation_key.push('x');
    assert!(!audits.recent(&other));
    let mut other = agent.clone();
    other.creation_fingerprint.push('x');
    assert!(!audits.recent(&other));
    assert!(!audits.recent(&numbered(&agent, 1)));
    audits.record(&agent, Instant::now() - HOUR);
    assert!(!audits.recent(&agent));
}

#[test]
fn a_full_map_loses_only_its_oldest_audit() {
    assert_eq!(oldest_audit(&[]), None);
    assert_eq!(oldest_audit(&[4]), Some(0));
    assert_eq!(oldest_audit(&[4, 1, 8, 7]), Some(2));
    let base = super::retained_decisions::agent();
    let audits = RetryAudits::default();
    let start = Instant::now();
    for number in 0..MAX_AUDITS {
        // Agent 7 has the oldest audit that is still fresh.
        let age = if number == 7 { 120 } else { 60 };
        audits.record(&numbered(&base, number), start - Duration::from_secs(age));
    }
    assert!(audits.recent(&numbered(&base, 7)));
    audits.record(&numbered(&base, MAX_AUDITS), start);
    let lost: Vec<_> = (0..=MAX_AUDITS)
        .filter(|number| !audits.recent(&numbered(&base, *number)))
        .collect();
    assert_eq!(lost, [7]);
}

#[test]
fn expired_audits_leave_a_full_map_before_any_fresh_audit() {
    let base = super::retained_decisions::agent();
    let audits = RetryAudits::default();
    let start = Instant::now();
    for number in 0..MAX_AUDITS {
        let age = if number == 7 { HOUR } else { HOUR / 2 };
        audits.record(&numbered(&base, number), start - age);
    }
    audits.record(&numbered(&base, MAX_AUDITS), start);
    let lost: Vec<_> = (0..=MAX_AUDITS)
        .filter(|number| !audits.recent(&numbered(&base, *number)))
        .collect();
    assert_eq!(lost, [7]);
}
