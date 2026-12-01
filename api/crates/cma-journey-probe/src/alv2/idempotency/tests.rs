use super::*;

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
            key: "key-1",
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
                },
            ),
        })
        .collect();
    let changed = PublicAttempt {
        attempt: "changed-attempt",
        key: "key-1",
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
            },
        ),
    };
    let terminal = terminal("operation-1");
    let reads = [witness(Source::PublicReceipt, OTHER, terminal)];
    let mut trial = PublicReplay {
        same_request: replies,
        changed_request: changed,
        durable_terminal: witness(Source::Mongo, OTHER, terminal),
        terminal_reads: reads.into(),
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
    let resumes: Vec<_> = (0..5)
        .map(|index| Reconnect {
            before: index + 6,
            after: index + 7,
            from_replica: if index == 0 { "replica-a" } else { "replica-b" },
            serving: witness(Source::Operator, ORIGINAL, "replica-b"),
            resume: interval(
                Source::Client,
                "client-clock",
                index * 400_000_000 + 3,
                index * 400_000_000 + 300_000_003,
            ),
            gap: interval(
                Source::Client,
                "client-clock",
                index * 400_000_000 + 2,
                index * 400_000_000 + 300_000_003,
            ),
        })
        .collect();
    let mut trial = LiveStream {
        agent: "agent-1",
        operation: "operation-1",
        turn: 7,
        original_replica: witness(Source::Operator, ORIGINAL, "replica-a"),
        reference: witness(Source::Operator, ORIGINAL, "abc€\ndef".as_bytes().to_vec()),
        received: witness(Source::Client, OTHER, units.clone()),
        log: witness(
            Source::Mongo,
            RECEIPT,
            LogWitness {
                operation: "operation-1",
                original_turn: 7,
                turn_effects: &["effect-1"],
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
    trial.reference.value = b"abc?\ndef".to_vec();
    assert_eq!(
        observe_live_stream(SCOPE, &trial),
        Err(Issue::Contradiction("exact_output_bytes"))
    );
    trial.reference.value = "abc€\ndef".as_bytes().to_vec();
    trial.log.value.sequences = vec![1, 3, 4, 5, 6];
    assert_eq!(
        observe_live_stream(SCOPE, &trial),
        Err(Issue::Contradiction("durable_log_continuity"))
    );
    trial.log.value.sequences = vec![1, 2, 3, 4, 5, 6];
    let mut excessive = trial.reconnects.pop().unwrap();
    excessive.resume.end.ticks_ns += 1;
    excessive.gap.end.ticks_ns += 1;
    trial.reconnects.push(excessive);
    assert_eq!(
        observe_live_stream(SCOPE, &trial),
        Err(Issue::Contradiction("resume_latency"))
    );
}

#[test]
fn operation_replay_preserves_terminal_identity() {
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
    let reconciliation = scopes.map(reconciliation);
    let retries = std::array::from_fn::<_, 3, _>(|n| {
        [scoped(
            scopes[n],
            Source::PublicReceipt,
            OTHER,
            admission(operations[n]),
        )]
    });
    let terminals = std::array::from_fn::<_, 3, _>(|n| {
        [scoped(
            scopes[n],
            Source::PublicReceipt,
            OTHER,
            terminal(operations[n]),
        )]
    });
    let mut trials: Vec<_> = operations
        .iter()
        .enumerate()
        .map(|(index, op)| OperationReplay {
            original: scoped(scopes[index], Source::Mongo, ORIGINAL, admission(op)),
            retries: &retries[index],
            settled: scoped(scopes[index], Source::Mongo, RECEIPT, terminal(op)),
            terminal_replays: &terminals[index],
            effects: scoped(
                scopes[index],
                Source::Runtime,
                OTHER,
                ReplayEffects {
                    operation: op,
                    effect_ids: &["effect-1"],
                    unauthorized_state_changed: false,
                },
            ),
            reconciliation: &reconciliation[index],
            successor: None,
            stale_authority: None,
            followup: None,
        })
        .collect();
    assert_eq!(check_operation_replay(&expected, &trials).unwrap().len(), 3);
    let extended = [scoped(
        scopes[2],
        Source::PublicReceipt,
        OTHER,
        Admission {
            deadline_ns: Some(26),
            ..admission("operation-3")
        },
    )];
    trials[2].retries = &extended;
    assert_eq!(
        check_operation_replay(&expected, &trials),
        Err(Issue::Contradiction("admission_identity_or_deadline"))
    );
    trials[2].retries = &retries[2];
    let altered = [scoped(
        scopes[2],
        Source::PublicReceipt,
        OTHER,
        TerminalReceipt {
            body_sha256: OTHER,
            ..terminal("operation-3")
        },
    )];
    trials[2].terminal_replays = &altered;
    assert_eq!(
        check_operation_replay(&expected, &trials),
        Err(Issue::Contradiction("terminal_receipt_identical"))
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
