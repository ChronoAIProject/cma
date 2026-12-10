use super::idle::{validate_memory, MemoryPolicy};
use super::metrics::{
    elapsed_from_aligned_utc, equal_capacity_cpu_balance, healthy_http, http_counts, idle_cpu,
    AttemptCounts, HttpAttempt, HttpOutcome, Point, Series, Window,
};
use super::mixed::{mixed_populations, SlaSample, P95_LIMITS_MS};
use super::readiness::{Evidence as Readiness, Handoff, ProcessReadiness};
use super::takeover::{
    Evidence as Takeover, FinalState, Operation, OperationKind, Receiver, ShardRecovery,
};
use super::{cases, validate, CheckError, Observations, Process, Workload, SECOND};

const IMAGE: &str = "candidate-image";
const PROCESSES: [Process<'static>; 3] =
    [process("a", "a2"), process("b", "b2"), process("c", "c2")];
const OLD: [Process<'static>; 3] = [process("a", "a1"), process("b", "b1"), process("c", "c1")];
const OK_HTTP: HttpAttempt = HttpAttempt {
    outcome: HttpOutcome::Response(200),
};

const fn process(replica: &'static str, incarnation: &'static str) -> Process<'static> {
    Process {
        replica,
        incarnation,
    }
}

fn exact(ns: u64) -> Window {
    Window {
        lower_ns: ns,
        upper_ns: ns,
    }
}

fn startup_readiness() -> [ProcessReadiness<'static>; 3] {
    PROCESSES.map(|process| ProcessReadiness {
        process,
        image_digest: IMAGE,
        first_readyz_200: Some(exact(2 * SECOND)),
        local_prerequisites_verified: true,
        catchup_pending_at_readiness: true,
        retained_ready_agrees: Some(true),
    })
}

fn rollout<'a>(
    readiness: &'a [ProcessReadiness<'a>],
    attempts: &'a [HttpAttempt],
) -> Readiness<'a> {
    Readiness {
        seeded_historical: 4_900,
        seeded_active: 100,
        candidate_am_image: IMAGE,
        started: &PROCESSES,
        ready: readiness,
        retained_ready_path_exists: true,
        required_indexes_verified: true,
        migration_verified: true,
        replaced: &OLD,
        handoffs: &[Handoff {
            from: OLD[0],
            to: PROCESSES[1],
            subject: "turn-subject",
            agent: "agent",
            turn: "1",
            before_cursor: 4,
            after_cursor: 5,
            first_sequence: 4,
            last_sequence: 6,
            received_sequences: &[4, 5, 6],
            content_digest_agrees: true,
            graceful_drain_confirmed: true,
            unexplained_stream_termination: false,
        }],
        public_attempts: attempts,
        public_attempt_window_covered: true,
    }
}

#[test]
fn readiness_requires_all_observed_processes() {
    let attempts = [OK_HTTP; 1_000];
    let mut observed = startup_readiness();
    assert_eq!(
        validate(
            Workload::Roll5k,
            Observations::Readiness(rollout(&observed, &attempts))
        ),
        Ok(())
    );
    assert_eq!(
        validate(
            Workload::Roll5k,
            Observations::Readiness(rollout(&observed[..2], &attempts))
        ),
        Err(CheckError::Blocked("missing_process_readiness"))
    );
    observed[1].first_readyz_200 = Some(exact(2 * SECOND + 1));
    assert_eq!(
        validate(
            Workload::Roll5k,
            Observations::Readiness(rollout(&observed, &attempts))
        ),
        Err(CheckError::Failed("process_readiness_over_two_seconds"))
    );
    let mut startup = rollout(&observed, &attempts);
    startup.seeded_historical = 50_000;
    assert_eq!(
        validate(Workload::Startup50k, Observations::Readiness(startup)),
        Err(CheckError::Failed("process_readiness_over_two_seconds"))
    );
}

#[test]
fn readiness_uses_conservative_cross_clock_bounds() {
    let attempts = [OK_HTTP];
    let mut observed = startup_readiness();
    observed[0].first_readyz_200 =
        Some(elapsed_from_aligned_utc(0, 1_000_000, 1_998_000_000, 1_000_000).unwrap());
    assert_eq!(observed[0].first_readyz_200.unwrap().upper_ns, 2 * SECOND);
    assert_eq!(
        validate(
            Workload::Roll5k,
            Observations::Readiness(rollout(&observed, &attempts))
        ),
        Ok(())
    );
    observed[0].first_readyz_200 =
        Some(elapsed_from_aligned_utc(0, 1_000_000, 1_998_000_000, 1_000_001).unwrap());
    assert_eq!(
        validate(
            Workload::Roll5k,
            Observations::Readiness(rollout(&observed, &attempts))
        ),
        Err(CheckError::Failed("process_readiness_over_two_seconds"))
    );
    observed[0].first_readyz_200 = None;
    assert_eq!(
        validate(
            Workload::Roll5k,
            Observations::Readiness(rollout(&observed, &attempts))
        ),
        Err(CheckError::Blocked("missing_first_readyz_200"))
    );
    observed[0].process = observed[1].process;
    assert_eq!(
        validate(
            Workload::Roll5k,
            Observations::Readiness(rollout(&observed, &attempts))
        ),
        Err(CheckError::Failed("duplicate_process_readiness"))
    );
}

#[test]
fn imported_clock_registry_requires_a_consistent_process_identity() {
    use super::super::types::{Artifact, Clock, Id, Ns, Sha, Source, Stamp, Utc};
    use super::imported::{clocks, elapsed_between};

    let clock = Clock {
        id: Id::new("c1").unwrap(),
        source: Source::K8sOperator,
        incarnation_ref: Id::new("process1").unwrap(),
        resolution_ns: Ns::new(1).unwrap(),
        alignment_error_ns: Ns::new(1_000_000).unwrap(),
        calibration_ref: Artifact {
            path: "calibration.json".to_owned(),
            sha256: Sha::new("0".repeat(64)).unwrap(),
            locator: None,
        },
    };
    let other = Clock {
        id: Id::new("c2").unwrap(),
        incarnation_ref: Id::new("process2").unwrap(),
        ..clock.clone()
    };
    let start = Stamp {
        clock_id: clock.id.clone(),
        utc: Utc::new("2025-01-01T00:00:00Z").unwrap(),
        mono_ns: None,
        uncertainty_ns: Ns::new(1_000_000).unwrap(),
    };
    let mut end = Stamp {
        clock_id: other.id.clone(),
        utc: Utc::new("2025-01-01T00:00:01.998Z").unwrap(),
        ..start.clone()
    };
    assert_eq!(
        elapsed_between(&start, &end, std::slice::from_ref(&clock)),
        Err(CheckError::Blocked("missing_workload_clock"))
    );
    let mut contradictory = other.clone();
    contradictory.id = clock.id.clone();
    assert_eq!(
        clocks(std::slice::from_ref(&clock), &[contradictory]),
        Err(CheckError::Failed("conflicting_workload_clock"))
    );
    let registry = clocks(&[clock], &[other]).unwrap();
    assert_eq!(
        elapsed_between(&start, &end, &registry).unwrap().upper_ns,
        2 * SECOND
    );
    end.uncertainty_ns = Ns::new(1_000_001).unwrap();
    assert_eq!(
        elapsed_between(&start, &end, &registry).unwrap().upper_ns,
        2 * SECOND + 1
    );
}

#[test]
fn cas_and_cpu_strict_boundaries_use_exact_ratios() {
    let counts = |failures| AttemptCounts {
        attempts: 1_000,
        failures,
    };
    assert_eq!(counts(9).cas(), Ok(()));
    assert_eq!(
        counts(10).cas(),
        Err(CheckError::Failed("cas_conflict_rate"))
    );
    assert_eq!(idle_cpu(54 * SECOND - 1, 1_800 * SECOND, 1_000), Ok(()));
    assert_eq!(
        idle_cpu(54 * SECOND, 1_800 * SECOND, 1_000),
        Err(CheckError::Failed("idle_cpu_percentage"))
    );
    assert_eq!(equal_capacity_cpu_balance(&[81, 100, 119]), Ok(()));
    assert_eq!(
        equal_capacity_cpu_balance(&[8, 10, 12]),
        Err(CheckError::Failed("mixed_cpu_mean_relative_imbalance"))
    );
}

#[test]
fn relay_and_http_rates_require_actual_attempts() {
    let counts = |attempts, failures| AttemptCounts { attempts, failures };
    assert_eq!(counts(100, 0).relay(), Ok(()));
    assert_eq!(
        counts(100, 1).relay(),
        Err(CheckError::Failed("relay_failure_rate"))
    );
    assert_eq!(
        counts(0, 0).relay(),
        Err(CheckError::Blocked("missing_counter_attempts"))
    );
    assert_eq!(
        healthy_http(&[]),
        Err(CheckError::Blocked("missing_public_http_attempts"))
    );
    let observed = [
        OK_HTTP,
        HttpAttempt {
            outcome: HttpOutcome::Response(503),
        },
        HttpAttempt {
            outcome: HttpOutcome::UnexpectedTransportFailure,
        },
    ];
    let report = http_counts(&observed).unwrap();
    assert_eq!(
        (
            report.attempts,
            report.server_errors,
            report.transport_failures
        ),
        (3, 1, 1)
    );
    assert_eq!(
        healthy_http(&observed),
        Err(CheckError::Failed("public_http_5xx"))
    );
    assert_eq!(
        healthy_http(&observed[2..]),
        Err(CheckError::Failed("unexpected_transport_failure"))
    );
}

#[test]
fn mixed_window_covers_required_operation_populations() {
    let subjects: Vec<_> = (0..100).map(|n| format!("operation-{n}")).collect();
    let mut samples = Vec::new();
    for (population, limit_ms) in P95_LIMITS_MS {
        for subject in &subjects {
            samples.push(SlaSample {
                population,
                subject,
                upper_elapsed_ns: Some(limit_ms * 1_000_000),
                failed: false,
            });
        }
    }
    assert_eq!(mixed_populations(&samples), Ok(()));
    assert_eq!(
        mixed_populations(&samples[..2_000]),
        Err(CheckError::Blocked("missing_mixed_sla_population"))
    );
    assert_eq!(
        mixed_populations(&samples[..2_099]),
        Err(CheckError::Blocked("incomplete_mixed_sla_population"))
    );
    for sample in &mut samples[..6] {
        *sample.upper_elapsed_ns.as_mut().unwrap() += 1;
    }
    assert_eq!(
        mixed_populations(&samples),
        Err(CheckError::Failed("mixed_sla_p95"))
    );
    samples[0].failed = true;
    assert_eq!(
        mixed_populations(&samples),
        Err(CheckError::Failed("failed_mixed_sla_attempt"))
    );
}

#[test]
fn mixed_gate_requires_complete_client_worker_and_replica_evidence() {
    use super::mixed::{self, Client, ClientAttempt, ReplicaMetrics, Worker, WorkerQuery};

    let ids: Vec<_> = (0..mixed::CLIENTS)
        .map(|count| format!("client-{count}"))
        .collect();
    let attempts: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            [ClientAttempt {
                id,
                started_ns: 0,
                finished_ns: mixed::DURATION_NS,
                serving_process: PROCESSES[index % PROCESSES.len()],
                request: OK_HTTP,
                synchronously_forwarded: index < 5,
            }]
        })
        .collect();
    let clients: Vec<_> = ids
        .iter()
        .zip(&attempts)
        .map(|(id, attempts)| Client { id, attempts })
        .collect();

    fn points(value: u64) -> [Point; 2] {
        [
            Point {
                time_ns: 0,
                value: 0,
            },
            Point {
                time_ns: mixed::DURATION_NS,
                value,
            },
        ]
    }

    fn metrics<'a>(process: Process<'a>, values: &'a [[Point; 2]; 5]) -> ReplicaMetrics<'a> {
        let series = |index: usize| Series {
            process,
            points: &values[index],
        };
        ReplicaMetrics {
            cpu_time: series(0),
            approved_cpu_millicores: 1_000,
            cas_attempts: series(1),
            cas_conflicts: series(2),
            relay_attempts: series(3),
            relay_failures: series(4),
        }
    }

    let a = [points(90), points(400), points(3), points(34), points(0)];
    let b = [points(100), points(300), points(3), points(33), points(0)];
    let mut c = [points(110), points(300), points(3), points(33), points(0)];
    let workers = [
        Worker::Sandbox,
        Worker::Workspace,
        Worker::Agent,
        Worker::Command,
    ];
    let queries = workers.map(|worker| WorkerQuery {
        worker,
        process: PROCESSES[0],
        owned_shards: &[1],
        predicate_shards: &[1],
        result_shards: &[1],
        predicate_before_pagination: true,
    });
    let ids: Vec<_> = (0..100).map(|index| format!("subject-{index}")).collect();
    let samples: Vec<_> = P95_LIMITS_MS
        .into_iter()
        .flat_map(|(population, limit)| {
            ids.iter().map(move |subject| SlaSample {
                population,
                subject,
                upper_elapsed_ns: Some(limit * 1_000_000),
                failed: false,
            })
        })
        .collect();
    let check = |c: &[[Point; 2]; 5]| {
        let replicas = [
            metrics(PROCESSES[0], &a),
            metrics(PROCESSES[1], &b),
            metrics(PROCESSES[2], c),
        ];
        validate(
            Workload::Mixed50,
            Observations::Mixed(mixed::Evidence {
                window: exact(mixed::DURATION_NS),
                metric_duration_ns: mixed::DURATION_NS,
                max_gap_ns: mixed::DURATION_NS,
                ready: &PROCESSES,
                clients: &clients,
                replicas: &replicas,
                cpu_basis_approved: true,
                cas_numerator_approved: true,
                commit_to_work_start_ns: &[4_999_999],
                worker_queries: &queries,
                samples: &samples,
            }),
        )
    };
    assert_eq!(check(&c), Ok(()));
    c[2] = points(4);
    assert_eq!(check(&c), Err(CheckError::Failed("cas_conflict_rate")));
}

#[test]
fn idle_memory_policy_and_counter_reset_are_checked() {
    let points: Vec<_> = (0..=120)
        .map(|n| Point {
            time_ns: n * 15 * SECOND,
            value: 1_000,
        })
        .collect();
    let duration = 1800 * SECOND;
    let gap = 15 * SECOND;
    let policy = MemoryPolicy {
        growth_limit_bps: 0,
        slope_limit_bytes_per_hour: 0,
    };
    fn series(points: &[Point]) -> Series<'_> {
        Series {
            process: PROCESSES[0],
            points,
        }
    }
    assert_eq!(
        validate_memory(&series(&points), duration, gap, policy),
        Ok(())
    );
    let growing: Vec<_> = points
        .iter()
        .enumerate()
        .map(|(i, point)| Point {
            value: point.value + i as u64,
            ..*point
        })
        .collect();
    assert_eq!(
        validate_memory(&series(&growing), duration, gap, policy),
        Err(CheckError::Failed("idle_memory_growth"))
    );
    assert_eq!(
        validate_memory(
            &series(&growing),
            duration,
            gap,
            MemoryPolicy {
                growth_limit_bps: 10_000,
                ..policy
            }
        ),
        Err(CheckError::Failed("idle_memory_slope"))
    );
    let mut missing = points.clone();
    missing.remove(4);
    assert_eq!(
        series(&missing).counter_delta(duration, gap),
        Err(CheckError::Blocked("metric_observation_gap"))
    );
    let mut reset = points;
    reset[5].value = 1;
    assert_eq!(
        series(&reset).counter_delta(duration, gap),
        Err(CheckError::Blocked(
            "counter_reset_or_inconsistent_incarnation"
        ))
    );
}

#[test]
fn takeover_requires_confirmed_shard_and_receiver_witnesses() {
    let kinds = [
        OperationKind::Create,
        OperationKind::StartAgent,
        OperationKind::Revive,
        OperationKind::Retire,
    ];
    let ids: Vec<_> = (0..20).map(|n| format!("operation-{n}")).collect();
    let mut operations: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(n, id)| Operation {
            subject: id,
            kind: kinds[n % kinds.len()],
            original_operation_id: id,
            final_operation_id: id,
            original_deadline_utc_ns: i128::from(90 * SECOND),
            final_deadline_utc_ns: i128::from(90 * SECOND),
            shard: if n < 4 { 1 } else { 2 },
            initial_owner: if n < 4 { PROCESSES[0] } else { PROCESSES[1] },
            final_state: Some(if n == 0 {
                FinalState::CleanRollback
            } else {
                FinalState::Terminal
            }),
            five_authorities_reconciled: true,
            duplicate_effects: 0,
            residual_effects: 0,
            stale_publications: 0,
        })
        .collect();
    fn candidate<'a>(
        operations: &'a [Operation<'a>],
        shards: &'a [ShardRecovery<'a>],
    ) -> Observations<'a> {
        Observations::Takeover(Takeover {
            before: &PROCESSES,
            survivors: &PROCESSES[1..],
            dead: Some(PROCESSES[0]),
            abrupt_loss_verified: true,
            worst_renewal_horizon_verified: true,
            operations,
            shard_recoveries: shards,
        })
    }
    let mut shards = [ShardRecovery {
        shard: 1,
        confirmed_owner: PROCESSES[1],
        epoch_before: 10,
        confirmed_epoch: 11,
        death_to_shard_confirmation: Some(exact(5 * SECOND - 1)),
        receiver_required: true,
        receiver: Some(Receiver {
            confirmed_owner: PROCESSES[1],
            confirmed_epoch: 11,
            death_to_confirmation: exact(5 * SECOND),
        }),
        overlapping_authority_observed: false,
        stale_authority_refused: true,
    }];
    assert_eq!(
        validate(Workload::Takeover20, candidate(&operations, &shards)),
        Ok(())
    );
    shards[0].receiver.as_mut().unwrap().death_to_confirmation = exact(5 * SECOND + 1);
    assert_eq!(
        validate(Workload::Takeover20, candidate(&operations, &shards)),
        Err(CheckError::Failed("takeover_over_five_seconds"))
    );
    let receiver = shards[0].receiver.take();
    shards[0].receiver_required = false;
    assert_eq!(
        validate(Workload::Takeover20, candidate(&operations, &shards)),
        Err(CheckError::Blocked("missing_confirmed_runtime_receiver"))
    );
    shards[0].receiver = receiver;
    shards[0].death_to_shard_confirmation = None;
    assert_eq!(
        validate(Workload::Takeover20, candidate(&operations, &shards)),
        Err(CheckError::Blocked("missing_confirmed_shard_authority"))
    );
    operations[0].final_state = Some(FinalState::Stuck);
    assert_eq!(
        validate(Workload::Takeover20, candidate(&operations, &shards)),
        Err(CheckError::Failed("takeover_stuck_or_unsettled_effect"))
    );
}

#[test]
fn catalog_covers_all_table_82_rows() {
    use super::{CaseClass, FaultKind, Row};

    let catalog = cases();
    let workloads: Vec<_> = catalog
        .iter()
        .filter(|case| case.class == CaseClass::Workload)
        .map(|case| (case.row, case.variant, case.expected_fault_kinds))
        .collect();
    assert_eq!(
        workloads,
        [
            (Row::Row821, "roll_5k", &[FaultKind::RollingRestart][..]),
            (Row::Row821, "startup_50k", &[]),
            (Row::Row822, "mixed_50", &[]),
            (Row::Row823, "idle_100", &[]),
            (Row::Row824, "takeover_20", &[FaultKind::AmAbruptLoss][..]),
        ],
    );
    let realism: Vec<_> = catalog
        .iter()
        .filter(|case| case.class == CaseClass::Realism)
        .map(|case| (case.row, case.variant))
        .collect();
    assert_eq!(
        realism,
        [
            (Row::Row821, "live_model_realism"),
            (Row::Row822, "live_model_realism"),
            (Row::Row823, "live_model_realism"),
            (Row::Row824, "live_model_realism"),
        ],
    );
    assert!(catalog.iter().all(|case| case.population == case.variant));
}
