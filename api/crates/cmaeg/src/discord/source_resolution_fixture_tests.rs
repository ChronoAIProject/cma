use super::*;
use crate::discord::{
    dispatch_fixture::Setup,
    status::{FailureCode, Outcome, Stage},
};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn production_resolution_reduces_reads_of_sealed_malformed_records_and_recovers() {
    let mut totals = Vec::new();
    for enabled in [false, true] {
        let setup = Setup::new(true).await;
        setup.journal.release().await.unwrap();
        let fixture = &setup.fixture;
        let record = fixture.record.clone();
        let keys = fixture.keys();
        // The seal opens successfully. The only failure before a second
        // channel GET is decoding this application record.
        *fixture.memory.channel.lock().unwrap() = cmaeg_core::seal::seal_blob(&keys, b"{").unwrap();
        fixture.memory.gateway.lock().unwrap()["session_start_limit"]["total"] = 0.into();
        let port = Arc::new(Production {
            membership: None,
            selection: setup.selection.clone(),
            routing: setup.state.routed.clone().unwrap(),
            records: fixture.records(),
            keys,
            resolver: setup.state.resolver.clone(),
            api: fixture.api.clone(),
            activity: setup.state.activity.clone(),
        });
        let policy = timing(
            &NativeDiscordConfig {
                enabled: true,
                authority_refused_backoff_enabled: enabled,
                ..NativeDiscordConfig::default()
            },
            true,
        );
        let statuses = setup.selection.status();
        let (signal, stop) = watch::channel(false);
        let start = fixture.memory.channel_gets.load(Ordering::SeqCst);
        let before_discovery = fixture.memory.user_calls.load(Ordering::SeqCst);
        let task = tokio::spawn(source_worker::run(
            port.clone(),
            record.clone(),
            stop,
            policy,
            statuses.clone(),
        ));

        tokio::time::sleep(Duration::from_millis(12_500)).await;
        let calls = fixture.memory.channel_gets.load(Ordering::SeqCst) - start;
        totals.push(calls);
        assert_eq!(
            statuses.view(&record, None).last_failure_code,
            Some(FailureCode::AuthorityRefused)
        );
        assert_eq!(
            fixture.memory.user_calls.load(Ordering::SeqCst),
            before_discovery
        );

        // Repair the same record with its original channel ID. The local
        // Discord fixture refuses Identify after successful source resolution.
        fixture.replace(&setup.channel);
        let resolved = runtime_source::resolve(&port.records, &port.keys, &port.resolver, &record)
            .await
            .unwrap();
        assert_eq!(
            resolved.channel.id,
            setup.channel.creation.as_ref().unwrap().channel_id
        );
        let view = tokio::time::timeout(Duration::from_secs(7), async {
            loop {
                let view = statuses.view(&record, Some(&resolved.revision));
                // Discovery can publish failure details before the worker records the retry.
                if view.outcome == Outcome::Retrying
                    && view.last_failure_stage == Some(Stage::Discovery)
                    && view.last_failure_code == Some(FailureCode::SessionLimitInvalid)
                    && view.identify == "not_attempted"
                {
                    break view;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the repaired source must reach discovery after the bounded retry");
        assert_eq!(view.outcome, Outcome::Retrying);
        assert_eq!(view.last_failure_stage, Some(Stage::Discovery));
        assert_eq!(
            view.last_failure_code,
            Some(FailureCode::SessionLimitInvalid)
        );
        assert_eq!(view.identify, "not_attempted");
        signal.send(true).unwrap();
        task.await.unwrap();
    }
    assert!((11..=13).contains(&totals[0]), "{totals:?}");
    assert!((4..=5).contains(&totals[1]), "{totals:?}");
}
