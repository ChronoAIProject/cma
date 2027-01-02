use std::{future::Future, time::Duration};

use cma_pools::ready_probe_policy::{
    should_retry_ready_probe, ReadyProbeErrorKind, ReadyProbeStage,
};
use cma_pools::{retry_prepared_ready_probe, ReadyProbeReport};
use tokio::time::{sleep, Instant};

#[test]
fn ready_probe_retries_only_the_exact_stage_and_error() {
    use ReadyProbeErrorKind::*;
    use ReadyProbeStage::*;

    for (stage, expected) in [
        (Runtime, [true, true, false]),
        (Session, [true, false, false]),
    ] {
        assert_eq!(
            [Unavailable, ClaimWaiting, Refused].map(|kind| should_retry_ready_probe(stage, kind)),
            expected,
        );
    }
}

#[tokio::test(start_paused = true)]
async fn ready_probe_retries_once_with_one_deadline_for_both_stages() {
    fn send<F: Future + Send>(future: F) -> F {
        future
    }

    let start = Instant::now();
    let mut calls = 0;
    let mut reports = Vec::new();
    let result = send(retry_prepared_ready_probe(
        &mut calls,
        |calls, stage| {
            Box::pin(async move {
                *calls += 1;
                *stage = ReadyProbeStage::Runtime;
                if *calls == 1 {
                    return Err("claim pending");
                }
                sleep(Duration::from_secs(6)).await;
                *stage = ReadyProbeStage::Session;
                sleep(Duration::from_secs(5)).await;
                Ok(true)
            })
        },
        |_| ReadyProbeErrorKind::ClaimWaiting,
        |stage, attempt, event| match event {
            ReadyProbeReport::Failed { error, retrying } => {
                reports.push((stage, attempt, *error, retrying));
            }
            ReadyProbeReport::TimedOut => reports.push((stage, attempt, "timeout", false)),
        },
        || "out of time",
    ))
    .await;
    assert_eq!(result, Err("out of time"));
    assert_eq!(calls, 2);
    assert_eq!(start.elapsed(), Duration::from_secs(15));
    assert_eq!(
        reports,
        [
            (ReadyProbeStage::Runtime, 1, "claim pending", true),
            (ReadyProbeStage::Session, 2, "timeout", false),
        ],
    );
}

#[tokio::test(start_paused = true)]
async fn ready_probe_preserves_first_or_second_refusal() {
    for (kind, expected_calls) in [
        (ReadyProbeErrorKind::ClaimWaiting, 1u8),
        (ReadyProbeErrorKind::Unavailable, 2),
    ] {
        let start = Instant::now();
        let mut calls = 0;
        let mut reports = Vec::new();
        let result = retry_prepared_ready_probe(
            &mut calls,
            |calls, stage| {
                Box::pin(async move {
                    *calls += 1;
                    *stage = ReadyProbeStage::Session;
                    Err::<bool, _>(*calls)
                })
            },
            |_| kind,
            |stage, attempt, event| {
                let ReadyProbeReport::Failed { error, retrying } = event else {
                    panic!("both probes return an error before the deadline");
                };
                reports.push((stage, attempt, *error, retrying));
            },
            || panic!("the deadline is never reached"),
        )
        .await;
        assert_eq!(result, Err(expected_calls));
        assert_eq!(calls, expected_calls);
        assert_eq!(
            start.elapsed(),
            Duration::from_secs(u64::from(expected_calls - 1) * 5)
        );
        assert_eq!(
            reports[0],
            (ReadyProbeStage::Session, 1, 1, expected_calls == 2)
        );
        if expected_calls == 2 {
            assert_eq!(reports[1], (ReadyProbeStage::Session, 2, 2, false));
        }
    }
}
