use cma_usage::credit_active_sweep::{
    credit_owner_poll_mode, credit_owner_poll_next, credit_sweep_fresh, credit_sweep_progress,
    credit_target_generation, start_credit_target_scan, CreditOwnerPage, CreditOwnerPoll,
    CreditPauseProgress,
};

#[test]
fn active_poll_keeps_worker_and_cursor() {
    assert!(matches!(
        credit_owner_poll_mode(Some("guarded")),
        CreditOwnerPoll::Drain("guarded")
    ));
    assert!(matches!(
        credit_owner_poll_mode::<&str>(None),
        CreditOwnerPoll::Refresh
    ));
    assert!(matches!(
        credit_owner_poll_next(Some("owner:after".into())),
        CreditOwnerPage::Resume(after) if after == "owner:after"
    ));
    assert!(matches!(
        credit_owner_poll_next(None),
        CreditOwnerPage::Restart { delay_seconds: 30 }
    ));
}

#[test]
fn only_unconfirmed_progress_stops_a_fresh_sweep() {
    assert!(!credit_sweep_fresh::<u64>(None));
    assert!(credit_sweep_fresh(Some(&8)));
    assert!(credit_sweep_progress(CreditPauseProgress::Admitted));
    assert!(credit_sweep_progress(CreditPauseProgress::PendingDrain));
    assert!(credit_sweep_progress(CreditPauseProgress::TargetChanged));
    assert!(!credit_sweep_progress(
        CreditPauseProgress::StandingUnconfirmed
    ));
}

#[test]
fn full_page_continues_past_every_rejected_target() {
    let mut rejected = start_credit_target_scan();
    for row in 0..100 {
        rejected.record(format!("sbx-bad-{row:03}"));
        assert_eq!(credit_target_generation(Some(0)), None);
    }
    assert_eq!(rejected.next(100).as_deref(), Some("sbx-bad-099"));

    let mut final_page = start_credit_target_scan();
    final_page.record("sbx-live".into());
    assert_eq!(credit_target_generation(Some(7)), Some(7));
    assert_eq!(credit_target_generation(None), None);
    assert_eq!(final_page.next(100), None);
}
