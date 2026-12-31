use std::time::Duration;

use cma_conversation_service::{
    prepared_relay::{next_attempt, retry_deadline, PreparedReceipt},
    prepared_wake_policy::PreparedAttempt,
};
use tokio::time::Instant;

#[test]
fn prepared_relay_preserves_wire_fields_and_optional_pod_uid() {
    let json = concat!(
        r#"{"operation_id":"operation","reservation_id":"reservation","sandbox_id":"sandbox","lane":"agent","#,
        r#""commit":"confirmed","wake_id":"wake","origin_pod":"pod","origin_pod_uid":"","origin_incarnation":"incarnation","committed_at_ms":9}"#
    );
    let receipt: PreparedReceipt<String, String> = serde_json::from_str(json).unwrap();
    assert!(receipt.valid_fields());
    assert_eq!(serde_json::to_string(&receipt).unwrap(), json);
    let bad = json.replace(
        r#""reservation_id":"reservation""#,
        r#""reservation_id":"""#,
    );
    let invalid: PreparedReceipt<String, String> = serde_json::from_str(&bad).unwrap();
    assert!(!invalid.valid_fields());
    let unknown = json.replace(r#""committed_at_ms":9"#, r#""committed_at_ms":9,"extra":1"#);
    assert!(serde_json::from_str::<PreparedReceipt<String, String>>(&unknown).is_err());
}

#[tokio::test(start_paused = true)]
async fn exhausted_prepared_window_restarts_at_exact_deadline() {
    let started = Instant::now();
    assert_eq!(retry_deadline(7, None), None);
    let deadline = retry_deadline(8, None);
    assert_eq!(deadline, Some(started + Duration::from_secs(30)));
    assert_eq!(
        next_attempt(7, deadline),
        PreparedAttempt::Send {
            attempt: 8,
            reset_cooldown: false
        }
    );
    assert_eq!(next_attempt(8, deadline), PreparedAttempt::Wait);
    tokio::time::advance(Duration::from_secs(29)).await;
    assert_eq!(next_attempt(8, deadline), PreparedAttempt::Wait);
    assert_eq!(retry_deadline(8, deadline), deadline);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        next_attempt(8, deadline),
        PreparedAttempt::Send {
            attempt: 1,
            reset_cooldown: true
        }
    );
}
