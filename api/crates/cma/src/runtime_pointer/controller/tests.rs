use super::*;

#[test]
fn zero_target_waits_within_deadline_and_times_out_after_deadline() {
    let since = "2026-11-28T00:00:00Z";
    let within = "2026-11-28T00:14:59Z";
    let expired = "2026-11-28T00:15:00Z";

    assert_eq!(
        prepared_action(0, since, within).unwrap(),
        PreparedAction::WaitZeroTarget
    );
    assert_eq!(
        prepared_action(0, since, expired).unwrap(),
        PreparedAction::Timeout
    );
    assert_eq!(
        prepared_action(2, since, within).unwrap(),
        PreparedAction::CheckReady
    );
    assert_eq!(
        prepared_action(2, since, expired).unwrap(),
        PreparedAction::Timeout
    );
    assert!(matches!(
        prepared_action(0, "not-a-timestamp", expired),
        Err(SandboxStoreError::Conflict)
    ));
}
