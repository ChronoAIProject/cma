use super::*;
use crate::config::suggestion_control::{Mode, Target};
use crate::store::suggestion_control::SuggestionControl;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an isolated Mongo replica set"]
async fn staging_late_ready_remains_observable_until_real_completion_is_committed() {
    let f = Fixture::with_control(Mode::LateReady).await;
    let operator = SuggestionControl::new(
        &f.other,
        Target {
            sandbox_id: f.parent.id.to_string(),
            agent_id: f.agent.id.to_string(),
        },
    );
    let mut scanner = (*f.other).clone();
    scanner.suggestion_control = Some(operator.clone());
    let attempts_before = f.gate.attempts();
    let completion = f.complete();
    let held = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let report = operator.read().await.unwrap().unwrap();
            if report.held_at_ms.is_some() {
                break report;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("validated completion was held before publication");
    let started = i64::try_from(f.claim.started_at_ms.unwrap()).unwrap();
    let deadline = f.claim.deadline_ms.unwrap();
    assert_eq!(held.claim_started_at_ms, Some(started));
    assert_eq!(held.claim_deadline_ms, Some(deadline as i64));
    assert_eq!(held.durable_status.as_deref(), Some("running"));
    assert_eq!(held.durable_has_set, Some(false));
    assert!(!operator.release(started).await.unwrap());
    assert!(!completion.is_finished());
    assert_eq!(f.gate.attempts(), attempts_before);

    // Keep the admitted claim's real deadline. Changing its document would
    // bypass the same-claim publication fence this control is meant to qualify.
    tokio::time::sleep(Duration::from_millis(
        deadline.saturating_sub(unix_millis()) + 1,
    ))
    .await;
    assert!(scanner
        .claim_suggestions(unix_millis())
        .await
        .unwrap()
        .is_none());
    let (status, reading) = read(&router(f.other.clone()), &f.agent, "owner").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reading["status"], "running");
    assert!(reading["set"].is_null());
    assert_eq!(f.row().await.get_str("status").unwrap(), "running");
    assert!(!operator.release(started - 1).await.unwrap());
    assert!(operator.release(started).await.unwrap());
    tokio::time::timeout(Duration::from_secs(5), completion)
        .await
        .expect("released result completed within the control grace period")
        .unwrap()
        .unwrap();

    let settled = operator.read().await.unwrap().unwrap();
    assert!(settled.released_at_ms.unwrap() >= deadline as i64);
    assert!(settled.settled_at_ms.unwrap() >= settled.released_at_ms.unwrap());
    assert!(settled.settled_at_ms.unwrap() < settled.expires_at_ms);
    assert_eq!(settled.durable_status.as_deref(), Some("ready"));
    assert_eq!(settled.durable_has_set, Some(true));
    assert_eq!(f.row().await.get_str("status").unwrap(), "ready");
    let (status, reading) = read(&router(f.other.clone()), &f.agent, "owner").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reading["status"], "ready");
    assert_eq!(
        reading["set"]["scope"]["turn_sequence"],
        f.claim.scope.turn_sequence
    );
    assert_eq!(
        reading["set"]["scope"]["answer_sequence"],
        f.claim.scope.answer_sequence
    );
    assert_eq!(
        reading["set"]["items"][0]["text"],
        "Explain SQLite backups."
    );
    assert!(scanner
        .claim_suggestions(settled.expires_at_ms as u64)
        .await
        .unwrap()
        .is_none());
    assert_eq!(f.row().await.get_str("status").unwrap(), "ready");
    f.cleanup().await;
}
