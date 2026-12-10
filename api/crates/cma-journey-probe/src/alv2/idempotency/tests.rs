use super::*;
use crate::alv2::types::{
    Artifact, Attempt, AttemptOutcome, Event, Fact, FactValue, Id, Int, Measure, MeasureUnit, Ns,
    Sha, Source as SchemaSource, Stamp, Subject, SubjectObservation, SubjectRole, UInt, Utc,
    Witness as SchemaWitness,
};
use std::collections::BTreeMap;

const SCOPE: &str = "synthetic-case";
const ORIGINAL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const RECEIPT: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn evidence(source: Source, artifact: &str) -> EvidenceRef<'_> {
    EvidenceRef {
        source,
        source_ref: "fixture-source",
        artifact,
        locator: "sample-1",
        scope: SCOPE,
    }
}

fn witness<T>(source: Source, artifact: &str, value: T) -> Witness<'_, T> {
    Witness {
        evidence: evidence(source, artifact),
        value,
    }
}

fn counter(source: Source, clock_id: &str, ticks_ns: u64) -> Counter<'_> {
    Counter {
        witness: evidence(source, ORIGINAL),
        clock_id,
        ticks_ns,
    }
}

fn interval(source: Source, clock_id: &str, start: u64, end: u64) -> Interval<'_> {
    Interval {
        start: counter(source, clock_id, start),
        end: counter(source, clock_id, end),
    }
}

fn schema_event(counter: &Counter<'_>) -> Event {
    let reference = counter.witness;
    let at = Stamp {
        clock_id: Id::new(counter.clock_id).unwrap(),
        utc: Utc::new("2026-01-01T00:00:00Z").unwrap(),
        mono_ns: Some(Ns::new(u128::from(counter.ticks_ns)).unwrap()),
        uncertainty_ns: Ns::new(0).unwrap(),
    };
    Event {
        at: at.clone(),
        witness: SchemaWitness {
            source: SchemaSource::Runner,
            source_ref: Id::new(reference.source_ref).unwrap(),
            at,
            artifact: Artifact {
                path: "runner.jsonl".into(),
                sha256: Sha::new(reference.artifact).unwrap(),
                locator: Some(Id::new(reference.locator).unwrap()),
            },
        },
    }
}

fn terminal(operation: &str) -> TerminalReceipt<'_> {
    TerminalReceipt {
        operation,
        receipt: "receipt-1",
        resource: "resource-1",
        state: "completed",
        status: 200,
        body_sha256: RECEIPT,
    }
}

fn comparison(source: Source, before: &'static str, settled: &'static str) -> Comparison<'static> {
    Comparison {
        before: EvidenceRef {
            locator: before,
            ..evidence(source, ORIGINAL)
        },
        settled: EvidenceRef {
            locator: settled,
            ..evidence(source, ORIGINAL)
        },
    }
}

fn reconciliation(scope: &'static str) -> Reconciliation<'static> {
    let mut result = Reconciliation {
        mongo: comparison(Source::Mongo, "mongo-before", "mongo-settled"),
        runtime: comparison(Source::Runtime, "runtime-before", "runtime-settled"),
        kubernetes: comparison(Source::Operator, "k8s-before", "k8s-settled"),
        nyxid: comparison(Source::NyxId, "nyx-before", "nyx-settled"),
        gateway: comparison(Source::Gateway, "gateway-before", "gateway-settled"),
    };
    for comparison in [
        &mut result.mongo,
        &mut result.runtime,
        &mut result.kubernetes,
        &mut result.nyxid,
        &mut result.gateway,
    ] {
        comparison.before.scope = scope;
        comparison.settled.scope = scope;
    }
    result
}

#[test]
fn receipt_and_effect_evidence_remain_independent() {
    let ids: Vec<_> = (0..20).map(|index| format!("attempt-{index}")).collect();
    let replies: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| PublicAttempt {
            attempt: id,
            key: RECEIPT,
            request_sha256: ORIGINAL,
            served_by: witness(
                Source::Operator,
                ORIGINAL,
                ["replica-a", "replica-b", "replica-c"][index % 3],
            ),
            response: witness(
                Source::PublicReceipt,
                OTHER,
                AttemptResponse {
                    status: 202,
                    operation: Some("operation-1"),
                    receipt: Some("receipt-1"),
                    resource: Some("resource-1"),
                    receipt_sha256: Some(OTHER),
                },
            ),
        })
        .collect();
    let changed = PublicAttempt {
        attempt: "changed-attempt",
        key: RECEIPT,
        request_sha256: OTHER,
        served_by: witness(Source::Operator, ORIGINAL, "replica-a"),
        response: witness(
            Source::PublicReceipt,
            OTHER,
            AttemptResponse {
                status: 422,
                operation: None,
                receipt: None,
                resource: None,
                receipt_sha256: None,
            },
        ),
    };
    let terminal = terminal("operation-1");
    let reads = vec![PublicAttempt {
        attempt: "terminal-read",
        key: RECEIPT,
        request_sha256: ORIGINAL,
        served_by: witness(Source::Operator, ORIGINAL, "replica-a"),
        response: witness(
            Source::PublicReceipt,
            OTHER,
            AttemptResponse {
                status: terminal.status,
                operation: Some(terminal.operation),
                receipt: Some(terminal.receipt),
                resource: Some(terminal.resource),
                receipt_sha256: Some(terminal.body_sha256),
            },
        ),
    }];
    let mut trial = PublicReplay {
        same_request: replies,
        changed_request: changed,
        durable_terminal: witness(Source::Mongo, OTHER, terminal),
        terminal_reads: reads,
        effects: witness(
            Source::Runtime,
            RECEIPT,
            Effects {
                operation: "operation-1",
                subjects: vec!["resource-1"],
                applied_effects: vec!["effect-1"],
                extra_quota_or_charge_count: 0,
            },
        ),
    };
    assert_eq!(trial.evaluate(SCOPE).unwrap()["legal_submission_count"], 20);
    let subject = Subject {
        subject_ref: Id::new("subject-1").unwrap(),
        role: SubjectRole::Primary,
        owner_ref: Id::new("owner-1").unwrap(),
        resource_ref: Id::new("resource-1").unwrap(),
        operation_ref: Some(Id::new("operation-1").unwrap()),
        parent_ref: None,
        original_request_sha256: Some(Sha::new(ORIGINAL).unwrap()),
    };
    let mut attempts: Vec<_> = trial
        .same_request
        .iter()
        .chain(std::iter::once(&trial.changed_request))
        .chain(&trial.terminal_reads)
        .enumerate()
        .map(|(index, projected)| {
            let mut time = counter(Source::PublicReceipt, "client-clock", index as u64 + 1);
            time.witness = projected.response.evidence;
            let event = schema_event(&time);
            let response = &projected.response.value;
            Attempt {
                attempt_id: Id::new(projected.attempt).unwrap(),
                ordinal: UInt::new(index as u64).unwrap(),
                subject_ref: subject.subject_ref.clone(),
                replica_ref: Some(Id::new(projected.served_by.value).unwrap()),
                request_sha256: Some(Sha::new(projected.request_sha256).unwrap()),
                logical_key_sha256: Some(Sha::new(projected.key).unwrap()),
                dispatch: event.at.clone(),
                finished: Some(event.at),
                http_status: Some(response.status),
                outcome: AttemptOutcome::Response,
                receipt_sha256: response.receipt_sha256.map(|sha| Sha::new(sha).unwrap()),
                resource_refs: response
                    .resource
                    .map(|id| Id::new(id).unwrap())
                    .into_iter()
                    .collect(),
                witness: event.witness,
            }
        })
        .collect();
    let subjects = [subject];
    assert_eq!(
        common::verify_submissions(&attempts, &subjects, &trial),
        Ok(())
    );
    let last = attempts.len() - 1;
    attempts[last].receipt_sha256 = Some(Sha::new(OTHER).unwrap());
    assert_eq!(trial.evaluate(SCOPE).unwrap()["legal_submission_count"], 20);
    assert_eq!(
        common::verify_submissions(&attempts, &subjects, &trial),
        Err(Issue::Contradiction("public_attempt_binding"))
    );
    trial.effects.evidence = evidence(Source::PublicReceipt, OTHER);
    assert!(trial.evaluate(SCOPE).is_err());
    trial.effects.evidence = evidence(Source::Runtime, RECEIPT);
    trial.effects.value.applied_effects = vec!["effect-1", "duplicate-effect"];
    assert_eq!(
        trial.evaluate(SCOPE),
        Err(Issue::Contradiction("independent_effect_count"))
    );
}

#[test]
fn checkpoint_latency_uses_runtime_source_clock() {
    let effect = RuntimeEffect {
        effect: "effect-1",
        operation: "operation-1",
        receipt_sha256: RECEIPT,
    };
    let mut trial = RuntimeRecovery {
        original: witness(Source::Runtime, ORIGINAL, effect),
        uncertainty: witness(
            Source::Operator,
            OTHER,
            RuntimeUncertainty {
                effect,
                completion_before_lost_reply: evidence(Source::Runtime, ORIGINAL),
            },
        ),
        recovered: witness(Source::Runtime, RECEIPT, effect),
        completion: counter(Source::Runtime, "runtime-clock", 1),
        checkpoint: interval(Source::Runtime, "runtime-clock", 2, 15_000_002),
        ledger: witness(
            Source::Runtime,
            OTHER,
            RuntimeLedger {
                original_effects: vec!["effect-1"],
                receipts: vec![RECEIPT],
                duplicate_setup_count: 0,
                duplicate_session_count: 0,
                orphan_processes: vec![],
                dirty_directories: vec![],
                retention_limit: 256,
            },
        ),
    };
    assert_eq!(
        trial.evaluate(SCOPE, Case::RepositoryReceipt).unwrap()["checkpoint_receipt_reused"],
        true
    );
    trial.checkpoint.end.ticks_ns += 1;
    assert_eq!(
        trial.evaluate(SCOPE, Case::RepositoryReceipt),
        Err(Issue::Contradiction("checkpoint_latency"))
    );
    trial.checkpoint.end.ticks_ns -= 1;
    trial.checkpoint.end.witness.source = Source::Client;
    assert!(trial.evaluate(SCOPE, Case::SessionReceipt).is_err());
}

#[test]
fn local_slot_and_provider_retirement_both_required() {
    let ids: Vec<_> = (0..10).map(|index| format!("delivery-{index}")).collect();
    let make_attempts = |obligation| {
        ids.iter()
            .enumerate()
            .map(|(index, id)| SettlementAttempt {
                attempt: id,
                operation: "operation-1",
                obligation,
                receipt: "receipt-1",
                applied: index == 0,
            })
            .collect::<Vec<_>>()
    };
    let local = make_attempts("slot-1");
    let external = make_attempts("issuance-1");
    let mut trial = Compensation {
        local: witness(
            Source::Mongo,
            ORIGINAL,
            LocalRelease {
                operation: "operation-1",
                obligation: "slot-1",
                receipt: "receipt-1",
                release_transaction: "txn-1",
                terminal_or_accept_transaction: "txn-1",
                slots: vec![1, 2, 1],
                admitted_slots: 2,
                observations: local,
            },
        ),
        credential: witness(
            Source::NyxId,
            OTHER,
            CredentialSettlement {
                operation: "operation-1",
                original_issuance: "issuance-1",
                receipt_issuance: "issuance-1",
                receipt: "receipt-1",
                disposition: RetirementDisposition::NoIssuance,
                active_keys_before: vec!["unaffected-key"],
                active_keys_settled: vec!["unaffected-key"],
                extra_charge_or_reservation_count: 0,
                observations: external,
            },
        ),
        delayed: Some(DelayedIssuance {
            configured_delay_ns: 3_000_000_000,
            observation: interval(Source::Operator, "issuer-clock", 1, 3_000_000_001),
            attempted_issuance: "issuance-1",
        }),
    };
    assert_eq!(
        trial
            .evaluate(SCOPE, Case::DelayedCredentialRetirement)
            .unwrap()["local_slot_delta"],
        0
    );
    trial.credential.value.active_keys_settled = vec!["unaffected-key", "leaked-key"];
    assert_eq!(
        trial.evaluate(SCOPE, Case::DelayedCredentialRetirement),
        Err(Issue::Contradiction("credential_inventory_or_extra_charge"))
    );
    trial.credential.value.active_keys_settled = vec!["unaffected-key"];
    trial.credential.value.receipt_issuance = "some-other-issuance";
    assert_eq!(
        trial.evaluate(SCOPE, Case::DelayedCredentialRetirement),
        Err(Issue::Contradiction("original_issuance_receipt"))
    );
}

#[test]
fn authority_conformance_requires_independent_layer_witnesses() {
    let original = OriginalAuthority {
        operation: "original",
        resource: "resource-1",
        generation: 7,
        fence: 4,
        boot: "old-boot",
    };
    let current = OriginalAuthority {
        operation: "successor",
        generation: 8,
        fence: 5,
        boot: "new-boot",
        ..original
    };
    let terminal = TerminalReceipt {
        state: "retired",
        ..terminal("successor")
    };
    let decision = |status| StaleDecision {
        attempt: "stale-attempt",
        original,
        current,
        refusal: "StaleFence",
        http_status: status,
        observed_checks: vec!["authority", "refuse"],
        phase: "terminal_successor",
    };
    let database = [witness(Source::Mongo, ORIGINAL, decision(None))];
    let runtime = [witness(Source::Runtime, OTHER, decision(Some(409)))];
    let mut trial = AuthorityTrial {
        original,
        current,
        successor_kind: Successor::Retire,
        before: witness(Source::Mongo, ORIGINAL, terminal),
        settled: witness(Source::Mongo, OTHER, terminal),
        database: database.into(),
        runtime: runtime.into(),
        runtime_absence: Some(witness(Source::Operator, RECEIPT, original)),
        state_mutations: witness(Source::Mongo, ORIGINAL, vec![]),
        physical_effects: witness(Source::Runtime, OTHER, vec![]),
    };
    assert_eq!(
        trial.evaluate(SCOPE, Case::StaleAuthorityRetire).unwrap()
            ["runtime_stale_authority_refusals"],
        1
    );
    trial.runtime.clear();
    assert_eq!(
        trial.evaluate(SCOPE, Case::StaleAuthorityRetire),
        Err(Issue::Missing("stale_authority_layer"))
    );
    let receipt_first = [witness(
        Source::Runtime,
        OTHER,
        StaleDecision {
            observed_checks: vec!["receipt", "authority", "refuse"],
            ..decision(Some(409))
        },
    )];
    trial.runtime = receipt_first.into();
    assert_eq!(
        trial.evaluate(SCOPE, Case::StaleAuthorityRetire),
        Err(Issue::Contradiction("stale_authority_order_or_refusal"))
    );
}

#[test]
fn resume_requires_exact_bytes_and_contiguous_units() {
    let units: Vec<_> = [b"abc".as_slice(), "€".as_bytes(), b"\n", b"d", b"e", b"f"]
        .into_iter()
        .enumerate()
        .map(|(index, bytes)| OutputUnit {
            bytes: bytes.to_vec(),
            agent: "agent-1",
            turn: 7,
            sequence: index as u64 + 1,
            wire_cursor: index as u64 + 6,
        })
        .collect();
    let connection_ids = [
        "connection-1",
        "connection-2",
        "connection-3",
        "connection-4",
        "connection-5",
    ];
    let disconnect_ids = [
        "disconnect-1",
        "disconnect-2",
        "disconnect-3",
        "disconnect-4",
        "disconnect-5",
    ];
    let resumed_event_ids = ["first-1", "first-2", "first-3", "first-4", "first-5"];
    let resumes: Vec<_> = (0..5)
        .map(|index| {
            let mut reconnect = Reconnect {
                connection: connection_ids[index as usize],
                before: index + 6,
                after: index + 7,
                from_replica: if index == 0 { "replica-a" } else { "replica-b" },
                serving: witness(Source::Operator, ORIGINAL, "replica-b"),
                resume: interval(
                    Source::Client,
                    "client-clock",
                    index * 400_000_000 + 3,
                    index * 400_000_000 + 299_999_003,
                ),
                gap: interval(
                    Source::Client,
                    "client-clock",
                    index * 400_000_000 + 2,
                    index * 400_000_000 + 299_999_003,
                ),
            };
            reconnect.gap.start.witness.locator = disconnect_ids[index as usize];
            reconnect.resume.start.witness.locator = connection_ids[index as usize];
            reconnect.gap.end.witness.locator = resumed_event_ids[index as usize];
            reconnect.resume.end.witness.locator = resumed_event_ids[index as usize];
            reconnect
        })
        .collect();
    let mut trial = LiveStream {
        agent: "agent-1",
        operation: "operation-1",
        turn: 7,
        original_replica: witness(Source::Operator, ORIGINAL, "replica-a"),
        reference: Some(witness(
            Source::Operator,
            ORIGINAL,
            "abc€\ndef".as_bytes().to_vec(),
        )),
        received: witness(Source::Client, OTHER, units.clone()),
        log: witness(
            Source::Mongo,
            RECEIPT,
            LogWitness {
                operation: "operation-1",
                original_turn: 7,
                turn_effects: vec!["effect-1"],
                sequences: vec![1, 2, 3, 4, 5, 6],
                output: units.clone(),
            },
        ),
        handoff: witness(
            Source::Operator,
            ORIGINAL,
            Handoff {
                drained_replica: "replica-a",
                serving_replica: "replica-b",
                original_turn: 7,
                connection: 1,
            },
        ),
        reconnects: resumes,
    };
    let positive = observe_live_stream(SCOPE, &trial).unwrap();
    assert_eq!(
        positive["observed_output_sha256"],
        positive["reference_output_sha256"]
    );
    let mut measurements = BTreeMap::new();
    let observations: Vec<_> = trial
        .reconnects
        .iter()
        .enumerate()
        .map(|(index, reconnect)| {
            let disconnect = schema_event(&reconnect.gap.start);
            let started = schema_event(&reconnect.resume.start);
            let first = schema_event(&reconnect.resume.end);
            for (name, start) in [("resume", &started), ("gap", &disconnect)] {
                measurements.insert(
                    format!("{name}_{}", index + 1),
                    Measure {
                        value: Ns::new(
                            first.at.mono_ns.unwrap().get() - start.at.mono_ns.unwrap().get(),
                        )
                        .unwrap(),
                        unit: MeasureUnit::Ns,
                        start: start.clone(),
                        end: first.clone(),
                        witness: first.witness.clone(),
                    },
                );
            }
            SubjectObservation {
                subject_ref: Id::new(reconnect.connection).unwrap(),
                facts: [
                    (
                        "last_committed_cursor".into(),
                        Fact {
                            value: FactValue::Int(Int::new(reconnect.before as i64).unwrap()),
                            witness: disconnect.witness.clone(),
                        },
                    ),
                    (
                        "first_received_cursor".into(),
                        Fact {
                            value: FactValue::Int(Int::new(reconnect.after as i64).unwrap()),
                            witness: first.witness.clone(),
                        },
                    ),
                ]
                .into(),
                events: [
                    ("disconnect".into(), disconnect),
                    ("reconnect_started".into(), started),
                    ("first_next_event".into(), first),
                ]
                .into(),
                measurements: BTreeMap::new(),
            }
        })
        .collect();
    assert_eq!(
        common::verify_reconnects(&measurements, &observations, &trial.reconnects),
        Ok(())
    );
    for name in ["resume_1", "gap_1"] {
        let measure = measurements.get_mut(name).unwrap();
        measure.end.witness.artifact.locator = Some(Id::new("different-event").unwrap());
    }
    assert_eq!(measurements["resume_1"].value.get(), 299_999_000);
    assert!(measurements["gap_1"].value.get() <= 300_000_000);
    assert_eq!(
        common::verify_reconnects(&measurements, &observations, &trial.reconnects),
        Err(Issue::Contradiction("reconnect_measurement_binding"))
    );
    trial.reference.as_mut().unwrap().value = b"abc?\ndef".to_vec();
    assert_eq!(
        observe_live_stream(SCOPE, &trial),
        Err(Issue::Contradiction("exact_output_bytes"))
    );
    trial.reference.as_mut().unwrap().value = "abc€\ndef".as_bytes().to_vec();
    trial.log.value.sequences = vec![1, 3, 4, 5, 6];
    assert_eq!(
        observe_live_stream(SCOPE, &trial),
        Err(Issue::Contradiction("durable_log_continuity"))
    );
    trial.log.value.sequences = vec![1, 2, 3, 4, 5, 6];
    let last = trial.reconnects.len() - 1;
    trial.reconnects[last].resume.end.ticks_ns += 1_000;
    trial.reconnects[last].gap.end.ticks_ns += 1_000;
    assert!(observe_live_stream(SCOPE, &trial).is_ok());
    trial.reconnects[last].resume.end.ticks_ns += 1;
    trial.reconnects[last].gap.end.ticks_ns += 1;
    assert_eq!(
        observe_live_stream(SCOPE, &trial),
        Err(Issue::Contradiction("resume_latency"))
    );
    trial.reconnects[last].resume.end.ticks_ns -= 1_001;
    trial.reconnects[last].gap.end.ticks_ns -= 1_001;
    trial.reference = None;
    assert!(super::stream::evaluate_stream(SCOPE, &trial, false).is_ok());
    assert_eq!(
        observe_live_stream(SCOPE, &trial),
        Err(Issue::Missing("deterministic_reference"))
    );
    let remaining = trial.reconnects.split_off(1);
    assert_eq!(
        observe_handoff(SCOPE, &trial).unwrap()["reconnect_count"],
        1
    );
    trial.reconnects.extend(remaining);
    check_realism_turn(trial);
}

fn check_realism_turn(stream: LiveStream<'_>) {
    use crate::alv2::{
        evidence::{sample_for_case, tests as fixture},
        types::{Execution, ModelMode},
    };

    let mut manifest = fixture::manifest();
    manifest.fixtures[0].model_mode = ModelMode::Live;
    manifest.fixtures[0].provider_ref = Some(fixture::id("provider"));
    let mut sample = sample_for_case(
        &manifest,
        &Sha::new(ORIGINAL).unwrap(),
        &manifest.cases[0],
        fixture::id(SCOPE),
        &fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(0), 1),
        Execution::Completed,
        fixture::id("observed"),
    )
    .unwrap();
    let subject = fixture::id("conversation");
    sample.subjects.push(Subject {
        subject_ref: subject.clone(),
        role: SubjectRole::Primary,
        owner_ref: manifest.fixtures[0].owner_ref.clone(),
        resource_ref: fixture::id(stream.agent),
        operation_ref: Some(fixture::id(stream.operation)),
        parent_ref: None,
        original_request_sha256: None,
    });
    let event = |reference: EvidenceRef<'_>, source, nanos| {
        let at = fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(nanos), 1);
        Event {
            at,
            witness: SchemaWitness {
                artifact: Artifact {
                    path: format!("{}.jsonl", reference.locator),
                    sha256: Sha::new(reference.artifact).unwrap(),
                    locator: Some(fixture::id(reference.locator)),
                },
                ..fixture::witness(reference.source_ref, source)
            },
        }
    };
    let started = evidence(Source::Runtime, ORIGINAL);
    let output = evidence(Source::Runtime, OTHER);
    let terminal = evidence(Source::Mongo, RECEIPT);
    let start_event = event(started, SchemaSource::Runtime, 10);
    let output_event = event(output, SchemaSource::Runtime, 20);
    let terminal_event = event(terminal, SchemaSource::MongoMajority, 30);
    sample.subject_observations.push(SubjectObservation {
        subject_ref: subject,
        events: [("first_prompt_started".into(), start_event)].into(),
        facts: BTreeMap::new(),
        measurements: BTreeMap::new(),
    });
    let projection = TrialContext {
        scope: SCOPE,
        fixture: evidence(Source::Operator, ORIGINAL),
        fixture_kind: "live",
        reconciliation: reconciliation(SCOPE),
        model: Some(ModelActivity {
            subject: "conversation",
            operation: stream.operation,
            turn: stream.turn,
            provider: "provider",
            started,
            output,
            terminal,
        }),
        trial: Trial::Streaming(stream),
    };
    assert_eq!(
        common::verify_real_model(&manifest, &sample, &projection),
        Err(Issue::Missing("model_output"))
    );
    let observation = &mut sample.subject_observations[0];
    observation.facts.extend([
        (
            "model_output_bytes".into(),
            Fact {
                value: FactValue::Int(Int::new(6).unwrap()),
                witness: output_event.witness.clone(),
            },
        ),
        (
            "turn_id".into(),
            Fact {
                value: FactValue::Int(Int::new(7).unwrap()),
                witness: terminal_event.witness.clone(),
            },
        ),
        (
            "terminal_state".into(),
            Fact {
                value: FactValue::Id(fixture::id("completed")),
                witness: terminal_event.witness.clone(),
            },
        ),
    ]);
    observation.events.extend([
        ("model_output".into(), output_event),
        ("terminal".into(), terminal_event),
    ]);
    assert_eq!(
        common::verify_real_model(&manifest, &sample, &projection),
        Ok(())
    );
}

#[test]
fn operation_replay_preserves_terminal_identity() {
    use crate::alv2::types::{CaseClass, Id, Ns, PlanCase, Row, UInt};

    fn scoped<'a, T>(
        scope: &'a str,
        source: Source,
        artifact: &'a str,
        value: T,
    ) -> Witness<'a, T> {
        let mut result = witness(source, artifact, value);
        result.evidence.scope = scope;
        result
    }
    let admission = |operation| Admission {
        request: OperationIdentity::Public {
            key: "key",
            request_sha256: ORIGINAL,
        },
        operation,
        kind: "turn_admit",
        receipt: "receipt-1",
        deadline_ns: Some(25),
    };
    let expected = ReplayExpectation {
        suffix: "turn_admit",
        durable_deadline: true,
        terminal_state: "completed",
        superseded: false,
        effect_count: 1,
        needs_stale_authority: false,
        followup_terminal_state: None,
    };
    let operations = ["operation-1", "operation-2", "operation-3"];
    let scopes = ["trial-1", "trial-2", "trial-3"];
    let planned = scopes.map(|scope| PlanCase {
        case_id: Id::new(scope).unwrap(),
        row_id: Row::Row814,
        variant: Id::new("operation_replay_turn_admit").unwrap(),
        population: Id::new("operation_replay_turn_admit").unwrap(),
        fixture_id: Id::new("fixture").unwrap(),
        class: CaseClass::Conformance,
        ordinal: UInt::new(0).unwrap(),
        max_observation_ns: Ns::new(1).unwrap(),
        expected_fault_kinds: vec![],
        scenario_offset_tolerance_ns: Ns::new(0).unwrap(),
        max_observation_gap_ns: Ns::new(0).unwrap(),
    });
    let transition = |index: usize, position, locator, phase| {
        let mut observation = scoped(
            scopes[index],
            Source::Mongo,
            ORIGINAL,
            ReceiptTransition {
                position,
                operation: operations[index],
                receipt: "receipt-1",
                phase,
            },
        );
        observation.evidence.locator = locator;
        observation
    };
    let mut trials: Vec<_> = operations
        .iter()
        .enumerate()
        .map(|(index, op)| OperationReplay {
            case_id: scopes[index],
            history: vec![
                transition(index, 1, "admitted", ReceiptPhase::Admitted),
                transition(index, 2, "terminal", ReceiptPhase::Terminal(terminal(op))),
            ],
            original: scoped(scopes[index], Source::Mongo, ORIGINAL, admission(op)),
            retries: vec![scoped(
                scopes[index],
                Source::PublicReceipt,
                OTHER,
                admission(op),
            )],
            settled: scoped(scopes[index], Source::Mongo, RECEIPT, terminal(op)),
            terminal_replays: vec![scoped(
                scopes[index],
                Source::PublicReceipt,
                OTHER,
                terminal(op),
            )],
            effects: scoped(
                scopes[index],
                Source::Runtime,
                OTHER,
                ReplayEffects {
                    operation: op,
                    effect_ids: vec!["effect-1"],
                    unauthorized_state_changed: false,
                },
            ),
            reconciliation: reconciliation(scopes[index]),
            successor: None,
            stale_authority: None,
            followup: None,
        })
        .collect();
    assert_eq!(
        check_operation_replay(&planned, &expected, &trials)
            .unwrap()
            .len(),
        3
    );
    trials[2].case_id = "case-outside-frozen-plan";
    assert_eq!(
        check_operation_replay(&planned, &expected, &trials),
        Err(Issue::Contradiction("frozen_operation_replay_case"))
    );
    trials[2].case_id = scopes[2];
    trials[2].original.value.kind = "turn_interrupt";
    assert_eq!(
        check_operation_replay(&planned, &expected, &trials),
        Err(Issue::Contradiction("original_admission"))
    );
    trials[2].original.value.kind = "turn_admit";
    trials[2].retries[0].value.deadline_ns = Some(26);
    assert_eq!(
        check_operation_replay(&planned, &expected, &trials),
        Err(Issue::Contradiction("admission_identity_or_deadline"))
    );
    trials[2].retries[0].value.deadline_ns = Some(25);
    trials[2].terminal_replays[0].value.body_sha256 = OTHER;
    assert_eq!(
        check_operation_replay(&planned, &expected, &trials),
        Err(Issue::Contradiction("terminal_receipt_identical"))
    );
    trials[2].terminal_replays[0].value.body_sha256 = RECEIPT;
    trials[2].history.extend([
        transition(2, 3, "regressed", ReceiptPhase::Executing),
        transition(
            2,
            4,
            "restored-terminal",
            ReceiptPhase::Terminal(terminal(operations[2])),
        ),
    ]);
    assert_eq!(
        check_operation_replay(&planned, &expected, &trials),
        Err(Issue::Contradiction("receipt_state_regressions"))
    );
}

#[test]
fn catalog_keeps_every_independent_trial_group_and_realism_row() {
    let catalog = conformance_cases();
    let rows = catalog
        .iter()
        .map(|case| case.row())
        .collect::<BTreeSet<_>>();
    let variants = catalog
        .iter()
        .map(|case| case.variant())
        .collect::<BTreeSet<_>>();
    assert_eq!(rows.len(), 5);
    assert_eq!(variants.len(), 10);
    assert!(catalog
        .iter()
        .all(|case| case.required_trials() == 3 && case.required_realism_per_row() == 1));
}
