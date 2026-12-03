use crate::alv2::multireplica::{
    metrics::{
        equal_capacity_cpu_balance, http_counts, idle_cpu, AttemptCounts, HttpAttempt, HttpOutcome,
        Window,
    },
    mixed::{mixed_populations, SlaSample, P95_LIMITS_MS},
    readiness::{Evidence, Handoff, ProcessReadiness},
    validate, CheckError, Observations, Process, Workload, SECOND,
};

fn rollout(readiness_ns: [u64; 3]) -> Result<(), CheckError> {
    let new = [("a", "a2"), ("b", "b2"), ("c", "c2")].map(|(replica, incarnation)| Process {
        replica,
        incarnation,
    });
    let old = [("a", "a1"), ("b", "b1"), ("c", "c1")].map(|(replica, incarnation)| Process {
        replica,
        incarnation,
    });
    let image = "fixture-am-image";
    let ready: Vec<_> = new
        .into_iter()
        .zip(readiness_ns)
        .map(|(process, ns)| ProcessReadiness {
            process,
            image_digest: image,
            first_readyz_200: Some(Window {
                lower_ns: ns,
                upper_ns: ns,
            }),
            local_prerequisites_verified: true,
            catchup_pending_at_readiness: true,
            retained_ready_agrees: Some(true),
        })
        .collect();
    let attempts = [HttpAttempt {
        outcome: HttpOutcome::Response(200),
    }; 1_000];
    let public = http_counts(&attempts)?;
    assert_eq!(public.attempts, 1_000);
    assert_eq!(public.server_errors, 0);
    assert_eq!(public.transport_failures, 0);
    validate(
        Workload::Roll5k,
        Observations::Readiness(Evidence {
            seeded_historical: 4_900,
            seeded_active: 100,
            candidate_am_image: image,
            started: &new,
            ready: &ready,
            retained_ready_path_exists: true,
            required_indexes_verified: true,
            migration_verified: true,
            replaced: &old,
            handoffs: &[Handoff {
                from: old[0],
                to: new[1],
                subject: "fixture-turn-subject",
                agent: "fixture-agent",
                turn: "fixture-turn",
                before_cursor: 4,
                after_cursor: 5,
                first_sequence: 4,
                last_sequence: 6,
                received_sequences: &[4, 5, 6],
                content_digest_agrees: true,
                graceful_drain_confirmed: true,
                unexplained_stream_termination: false,
            }],
            public_attempts: &attempts,
            public_attempt_window_covered: true,
        }),
    )
}

#[test]
fn f13_all_replica_readiness_observations_equal_the_inclusive_limit() {
    assert_eq!(rollout([2 * SECOND; 3]), Ok(()));
}

#[test]
fn f14_one_slow_replica_fails_despite_faster_peers() {
    assert_eq!(
        rollout([SECOND, 2 * SECOND + 1, SECOND]),
        Err(CheckError::Failed("process_readiness_over_two_seconds"))
    );
}

fn mixed_limits(conflicts: u64) -> Result<(), CheckError> {
    let subject_ids: Vec<_> = (0..100).map(|index| format!("subject-{index}")).collect();
    let observations: Vec<_> = P95_LIMITS_MS
        .into_iter()
        .flat_map(|(population, limit)| {
            subject_ids.iter().map(move |subject| SlaSample {
                population,
                subject,
                upper_elapsed_ns: Some(limit * 500_000),
                failed: false,
            })
        })
        .collect();
    assert_eq!(mixed_populations(&observations), Ok(()));
    assert_eq!(equal_capacity_cpu_balance(&[90, 100, 110]), Ok(()));
    let relay = AttemptCounts {
        attempts: 100,
        failures: 0,
    };
    assert_eq!(relay.relay(), Ok(()));
    AttemptCounts {
        attempts: 1_000,
        failures: conflicts,
    }
    .cas()
}

#[test]
fn f15_mixed_cas_at_nine_per_thousand_passes() {
    assert_eq!(mixed_limits(9), Ok(()));
}

#[test]
fn f16_mixed_cas_at_ten_per_thousand_fails() {
    assert_eq!(
        mixed_limits(10),
        Err(CheckError::Failed("cas_conflict_rate"))
    );
}

#[test]
fn f17_one_replica_at_three_percent_idle_cpu_fails() {
    let window = 1_800 * SECOND;
    assert_eq!(idle_cpu(20 * SECOND, window, 1_000), Ok(()));
    assert_eq!(idle_cpu(30 * SECOND, window, 1_000), Ok(()));
    assert_eq!(
        idle_cpu(54 * SECOND, window, 1_000),
        Err(CheckError::Failed("idle_cpu_percentage"))
    );
}

#[test]
fn f18_equal_capacity_cpu_imbalance_at_twenty_percent_fails() {
    assert_eq!(
        equal_capacity_cpu_balance(&[72 * SECOND, 90 * SECOND, 108 * SECOND]),
        Err(CheckError::Failed("mixed_cpu_mean_relative_imbalance"))
    );
}
