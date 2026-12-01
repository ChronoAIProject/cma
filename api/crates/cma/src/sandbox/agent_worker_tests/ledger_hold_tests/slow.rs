use super::*;

#[tokio::test(start_paused = true)]
async fn ledger_hold_delay_starts_after_slow_failure_on_every_effect_path() {
    for (step, effect, _) in CASES {
        let mut h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        h.now = SystemTime::UNIX_EPOCH
            + Duration::from_secs(
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
            );
        let initial = prepare(&h, step).await;
        let receiver = observe_receiver(&mut h).await;
        receiver.refuse_after(
            effect,
            AdapterError::RuntimeLedgerHold("synthetic runtime hold".into()),
            Duration::from_secs(70),
        );
        let at = due(&initial).max(h.now);
        assert!(worker(&h, h.store.clone(), "slow-holder")
            .run_one(&initial.id, at)
            .await
            .unwrap());
        let held = h.stored(&initial.id).await;
        assert_eq!(held.work.step, step);
        assert_eq!(held.status, initial.status);
        assert!(held.work.lease.is_none());
        assert_eq!(
            due(&held),
            at + Duration::from_secs(100),
            "{step:?}: retry must follow the completed failure"
        );
        assert_eq!(held.work.attempts, 1);
    }
}
