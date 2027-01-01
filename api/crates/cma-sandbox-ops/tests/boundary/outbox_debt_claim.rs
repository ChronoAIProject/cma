//! The claim on a cleanup debt: who takes it, and how its attempt ends.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_claim_storage::ClaimRows;
use cma_core_store::outbox_debt_storage::WriterError;
use cma_sandbox_ops::outbox_attempt_rules::*;
use cma_sandbox_ops::outbox_debt_claim::*;
use cma_sandbox_ops::outbox_records::admission::{decode_admission, encode_admission, ADMISSION};
use cma_sandbox_ops::outbox_records::late_mint_watch::{
    settled_with_watch_fields, LateMintWatchHandoff, LateMintWatchTarget,
};
use cma_sandbox_ops::outbox_records::DebtPayload;
use cma_sandbox_ops::outbox_rules::AttemptError;
use cma_sandbox_ops::outbox_shared_values::{DebtResource, Origin};
use cma_types::{CompensationDebtKind, DeterministicKeyTree, OutboxStatus, SandboxId, SubjectId};
use layer2_core::sandbox::RetirementAuthorityVersion;

use super::scripted_server::{found, matched, names, server};

fn candidate(origin: Option<Origin>, payload: DebtPayload, attempts: u64) -> DebtCandidate {
    DebtCandidate {
        debt_key: "debt".into(),
        sandbox_id: "sandbox".into(),
        kind: CompensationDebtKind::ChannelUnbind,
        mint_quiescence_anchor_ms: None,
        credential_issuance_authority: None,
        next_attempt_at_ms: 1,
        origin_fence: Some(7),
        shard_id: 3,
        attempts,
        claim_revision: Some(attempts),
        owner_id: SubjectId::new("owner"),
        origin,
        payload,
        reauthorization_parked: false,
        reauthorization_admission: None,
        sealed_grant: None,
        stored_origin_fence: None,
        stored_claim: None,
        stored_claim_revision: None,
        stored_effect: Document::new(),
    }
}

#[test]
fn only_a_recorded_origin_with_a_readable_payload_names_an_effect() {
    let origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("sandbox".into())),
        sandbox_id: SandboxId("sandbox".into()),
        owner_id: SubjectId::new("owner"),
        op_id: "operation".into(),
        op_fence: 7,
        write_fence: 9,
    };
    let readable = || DebtPayload::Channels(Vec::new());
    // Every other payload that can be read names the same effect of the same target, and another one of another target.
    for payload in [
        DebtPayload::Credentials(Vec::new()),
        DebtPayload::HomeGroup(Vec::new()),
        DebtPayload::MigratedCredential {
            mint: None,
            key_ids: Vec::new(),
            unobserved: true,
        },
        DebtPayload::MigratedHome(Document::new()),
    ] {
        let debt = candidate(Some(origin.clone()), payload, 0);
        let key = debt.effect_key("unbind", "target");
        assert!(key.is_some());
        assert_ne!(key, debt.effect_key("unbind", "other"));
    }
    let damaged = || DebtPayload::Invalid(AttemptError::InvalidPayload);
    let expected = DeterministicKeyTree::new("sandbox", "operation", 7).compensation_effect_key(
        CompensationDebtKind::ChannelUnbind,
        "unbind",
        "target",
    );
    // A retry of the same debt keeps the key. Each other value changes it.
    for attempts in [0, 1, 8] {
        let debt = candidate(Some(origin.clone()), readable(), attempts);
        assert_eq!(debt.effect_key("unbind", "target"), Some(expected.clone()));
        assert_ne!(debt.effect_key("unbind", "other"), Some(expected.clone()));
        assert_ne!(debt.effect_key("revoke", "target"), Some(expected.clone()));
    }
    assert!(candidate(None, readable(), 0)
        .effect_key("unbind", "target")
        .is_none());
    assert!(candidate(Some(origin), damaged(), 0)
        .effect_key("unbind", "target")
        .is_none());
    assert!(candidate(None, damaged(), 0)
        .effect_key("unbind", "target")
        .is_none());
}

#[test]
fn only_an_exhausted_counter_replaces_the_payload() {
    let ceiling = i64::MAX as u64;
    for (attempts, revision, exhausted) in [
        (0, None, false),
        (ceiling - 1, Some(ceiling - 1), false),
        (ceiling, None, true),
        (0, Some(ceiling), true),
        (ceiling, Some(ceiling), true),
    ] {
        let mut found = candidate(None, DebtPayload::Channels(Vec::new()), attempts);
        found.claim_revision = revision;
        let mut expected = found.clone();
        if exhausted {
            expected.payload = DebtPayload::Invalid(AttemptError::CounterExhausted);
        }
        assert_eq!(found.with_counters_checked(), expected);
    }
}

#[test]
fn an_admission_keeps_its_fields_and_refusals() {
    let original = RetirementAuthorityVersion {
        grant: [0xab; 16],
        scope: [0x17; 32],
        granted_at_ms: 41,
        token_generation: Some(4),
    };
    let admission = encode_admission(&original).unwrap();
    assert_eq!(
        admission.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "grant_id",
            "scope_digest",
            "granted_at_ms",
            "token_generation"
        ]
    );
    assert_eq!(
        admission,
        doc! {
            "grant_id": "ab".repeat(16), "scope_digest": "17".repeat(32),
            "granted_at_ms": 41_i64, "token_generation": 4_i64
        }
    );
    assert_eq!(
        decode_admission(&doc! {ADMISSION: admission.clone()}).unwrap(),
        Some(original)
    );
    assert_eq!(decode_admission(&Document::new()).unwrap(), None);
    let mut omitted = admission.clone();
    omitted.remove("token_generation");
    let absent = decode_admission(&doc! {ADMISSION: omitted})
        .unwrap()
        .unwrap();
    assert_eq!(absent.token_generation, None);

    for (field, value) in [
        ("unknown", Bson::Null),
        ("token_generation", Bson::Int32(4)),
        ("token_generation", Bson::Int64(0)),
        ("granted_at_ms", Bson::Int32(41)),
        ("granted_at_ms", Bson::Int64(-1)),
        ("grant_id", Bson::String("AB".repeat(16))),
    ] {
        let mut modified = admission.clone();
        modified.insert(field, value);
        assert!(
            matches!(
                decode_admission(&doc! {ADMISSION: modified}),
                Err(WriterError::Invalid("reauthorization admission"))
            ),
            "field {field}"
        );
    }
    assert!(matches!(
        decode_admission(&doc! {ADMISSION: Bson::Null}),
        Err(WriterError::Invalid("reauthorization admission"))
    ));

    let overflow = i64::MAX as u64 + 1;
    let invalid_time = RetirementAuthorityVersion {
        granted_at_ms: overflow,
        token_generation: Some(overflow),
        ..original
    };
    let invalid_generation = RetirementAuthorityVersion {
        token_generation: Some(overflow),
        ..original
    };
    assert!(matches!(
        encode_admission(&invalid_time),
        Err(WriterError::Invalid("reauthorization admission"))
    ));
    assert!(matches!(
        encode_admission(&invalid_generation),
        Err(WriterError::Invalid("BSON integer range"))
    ));
}

#[test]
fn only_another_named_holder_is_asked() {
    assert_eq!(holder_to_ask(Some("former"), "member"), Some("former"));
    // Names are compared as they are stored.
    assert_eq!(holder_to_ask(Some(" member"), "member"), Some(" member"));
    for stored in [None, Some(""), Some("member")] {
        assert_eq!(holder_to_ask(stored, "member"), None);
    }
}

#[test]
fn each_claim_counts_one_on() {
    assert_eq!(next_debt_revision(None), Some(1));
    assert_eq!(next_debt_revision(Some(0)), Some(1));
    assert_eq!(next_debt_revision(Some(i64::MAX - 1)), Some(i64::MAX));
    assert_eq!(next_debt_revision(Some(i64::MAX)), None);
}

#[test]
fn a_claim_keeps_the_first_refusal() {
    let (first, second) = (AttemptError::CounterExhausted, AttemptError::InvalidPayload);
    assert_eq!(claim_refusal(Some(first), Some(second)), Some(first));
    assert_eq!(claim_refusal(Some(first), None), Some(first));
    assert_eq!(claim_refusal(None, Some(second)), Some(second));
    assert_eq!(claim_refusal(None, None), None);
}

#[test]
fn a_refused_or_exhausted_debt_ends_only_as_a_dead_letter() {
    use AttemptAdmission::{Admitted, Exhausted, RefusedDebt};
    let invalid = Some(AttemptError::InvalidPayload);
    let other = Some(AttemptError::InvalidEnvelope);
    for attempts in [None, Some(0), Some(i64::MAX - 1), Some(i64::MAX)] {
        // The refusal of the debt is asked before the count.
        assert_eq!(attempt_admission(invalid, None, attempts), RefusedDebt);
        assert_eq!(attempt_admission(invalid, other, attempts), RefusedDebt);
        assert_eq!(attempt_admission(invalid, invalid, attempts), Admitted);
        assert_eq!(attempt_admission(None, other, attempts), Admitted);
    }
    let open = |attempts| attempt_admission(None, None, Some(attempts));
    assert_eq!(open(i64::MAX - 1), Admitted);
    assert_eq!(open(i64::MAX), Exhausted);
}

#[test]
fn each_report_ends_the_attempt_in_its_own_way() {
    use AttemptEnd as End;
    use AttemptReport::*;
    let (held, other) = (
        Held {
            error: AttemptError::ReauthorizationRequired,
        },
        Held {
            error: AttemptError::Unavailable,
        },
    );
    for (report, end) in [
        (Settled, End::Settled),
        (HomeSettled, End::Settled),
        (Readmitted, End::Pending),
        (held, End::Pending),
        (other, End::HoldReason),
        (DeadLetter, End::DeadLetter),
    ] {
        // Only a repeat depends on the counters and the time, only a settlement on the evidence.
        for (revision, attempts) in [(1, 0), (i64::MAX, i64::MAX)] {
            for (migration, home) in [(false, false), (true, false), (false, true), (true, true)] {
                let expected = match report {
                    Settled if migration || home => End::NeedsEvidence,
                    _ => end,
                };
                let actual = attempt_end(report, migration, home, revision, attempts, 10);
                assert_eq!(actual, expected);
            }
        }
    }
    let again = |next_at_ms, revision, attempts| {
        attempt_end(Repeated { next_at_ms }, true, false, revision, attempts, 10)
    };
    assert_eq!(again(11, i64::MAX - 1, i64::MAX - 2), End::Pending);
    assert_eq!(again(10, 1, 0), End::RetryTime);
    // The counters are asked before the time.
    assert_eq!(again(10, i64::MAX, 0), End::Exhausted);
    assert_eq!(again(10, 1, i64::MAX - 1), End::Exhausted);
}

#[test]
fn the_count_of_attempts_stops_at_its_last_number() {
    assert_eq!(attempt_step(0), 1);
    assert_eq!(attempt_step(i64::MAX - 1), 1);
    assert_eq!(attempt_step(i64::MAX), 0);
}

fn token(invalid: Option<AttemptError>, attempts: i64) -> ClaimToken {
    ClaimToken {
        debt_key: "debt".into(),
        member: "member".into(),
        revision: 5,
        expires_at_ms: 90,
        invalid,
        settlement_blocked: false,
        home: None,
        stored_effect: doc! {"attempts": attempts},
    }
}

fn text<T: std::fmt::Debug>(result: Result<T, WriterError>) -> &'static str {
    match result {
        Err(WriterError::Invalid(text)) => text,
        other => panic!("expected a refusal: {other:?}"),
    }
}

#[test]
fn the_result_of_an_ended_claim_is_not_written() {
    let lost = AttemptError::InvalidPayload;
    let dead = |error| AttemptResult::DeadLetter { error };
    let counters = |attempts| AttemptCounters {
        revision: 5,
        attempts,
    };
    // After its end a claim is not checked any further.
    for now in [90, 91] {
        let ended = attempt_counters(&token(Some(lost), 2), &dead(lost), now);
        assert_eq!(ended.unwrap(), None);
        let other = dead(AttemptError::Unavailable);
        let ended = attempt_counters(&token(Some(lost), 2), &other, now);
        assert_eq!(ended.unwrap(), None);
    }
    let read = attempt_counters(&token(Some(lost), i64::MAX), &dead(lost), 89);
    assert_eq!(read.unwrap(), Some(counters(i64::MAX)));
    let other = dead(AttemptError::Unavailable);
    let read = attempt_counters(&token(Some(lost), i64::MAX), &other, 89);
    assert_eq!(text(read), "invalid debt requires dead letter");
    let retry = AttemptResult::Retry {
        next_attempt_at_ms: 99,
        error: AttemptError::Unavailable,
    };
    let mut malformed = token(Some(lost), 2);
    malformed.stored_effect.insert("attempts", Bson::Null);
    for outcome in [&other, &retry] {
        assert_eq!(attempt_counters(&malformed, outcome, 90).unwrap(), None);
        let read = attempt_counters(&malformed, outcome, 89);
        assert_eq!(text(read), "invalid debt requires dead letter");
    }
    assert!(attempt_counters(&malformed, &dead(lost), 89).is_err());
    malformed.revision = u64::MAX;
    let read = attempt_counters(&malformed, &other, 89);
    assert_eq!(text(read), "invalid debt requires dead letter");
    let read = attempt_counters(&malformed, &dead(lost), 89);
    assert_eq!(text(read), "BSON integer range");
    let read = attempt_counters(&token(None, 2), &retry, 89);
    assert_eq!(read.unwrap(), Some(counters(2)));
    let read = attempt_counters(&token(None, i64::MAX), &retry, 89);
    assert_eq!(text(read), "debt attempt counter is exhausted");
}

#[test]
fn each_end_writes_its_own_evidence() {
    use OutboxStatus::{DeadLetter, Pending, Settled};
    let counters = AttemptCounters {
        revision: 5,
        attempts: 2,
    };
    let fields = |outcome| attempt_fields(&token(None, 2), counters, outcome, 70);
    let evidence_id = || "evidence".to_owned();
    let handoff = LateMintWatchHandoff {
        targets: vec![LateMintWatchTarget {
            mint_op_id: "mint".into(),
            provider_identity: "provider".into(),
            request_digest: "a".repeat(64),
        }],
        initial_delay_ms: 10,
        horizon_ms: 100,
    };
    let admission = RetirementAuthorityVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 41,
        token_generation: None,
    };
    let unavailable = AttemptError::Unavailable;
    let reauthorize = AttemptError::ReauthorizationRequired;
    let defer = |anchor_ms| AttemptResult::DeferMintQuiescence {
        next_attempt_at_ms: 99,
        anchor_ms,
    };
    for (outcome, status, expected) in [
        (
            AttemptResult::Settled {
                evidence_id: evidence_id(),
            },
            Settled,
            settled_with_watch_fields("evidence", None, 70).unwrap(),
        ),
        (
            AttemptResult::SettledWithLateMintWatch {
                evidence_id: evidence_id(),
                watch: handoff.clone(),
            },
            Settled,
            settled_with_watch_fields("evidence", Some(&handoff), 70).unwrap(),
        ),
        (
            AttemptResult::Readmit { admission },
            Pending,
            doc! {
                "last_error": "reauthorization_required",
                ADMISSION: encode_admission(&admission).unwrap(),
            },
        ),
        (
            AttemptResult::Hold { error: reauthorize },
            Pending,
            doc! {
                "last_error": "reauthorization_required",
                "hold": {"reason": "reauthorization_required", "at_ms": 70_i64},
            },
        ),
        (
            AttemptResult::Retry {
                next_attempt_at_ms: 99,
                error: AttemptError::AuthorityMismatch,
            },
            Pending,
            doc! {"next_attempt_at_ms": 99_i64, "last_error": "authority_mismatch"},
        ),
        (
            defer(None),
            Pending,
            doc! {"next_attempt_at_ms": 99_i64, "last_error": "unavailable"},
        ),
        (
            defer(Some(33)),
            Pending,
            doc! {
                "next_attempt_at_ms": 99_i64, "last_error": "unavailable",
                "pending_activated_at_ms": 33_i64,
            },
        ),
        (
            AttemptResult::DeadLetter { error: unavailable },
            DeadLetter,
            doc! {"last_error": "unavailable"},
        ),
    ] {
        assert_eq!(fields(outcome).unwrap(), (status, expected));
    }
    let retry = |next_attempt_at_ms| AttemptResult::Retry {
        next_attempt_at_ms,
        error: unavailable,
    };
    assert_eq!(text(fields(retry(70))), "retry due time");
    for error in [
        unavailable,
        AttemptError::AuthorityMismatch,
        AttemptError::ProofUnavailable,
        AttemptError::InvalidPayload,
        AttemptError::InvalidEnvelope,
        AttemptError::CounterExhausted,
    ] {
        assert_eq!(text(fields(AttemptResult::Hold { error })), "hold reason");
    }

    // A repeat after the last number closes the debt with the reason of the counter.
    for counters in [
        AttemptCounters {
            revision: i64::MAX,
            attempts: 0,
        },
        AttemptCounters {
            revision: 1,
            attempts: i64::MAX - 1,
        },
    ] {
        let end = attempt_fields(&token(None, 2), counters, retry(99), 70);
        let expected = doc! {"last_error": "counter_exhausted"};
        assert_eq!(end.unwrap(), (DeadLetter, expected));
    }

    // A settlement without evidence is not enough for a blocked debt or a debt of a Home.
    let blocked = ClaimToken {
        settlement_blocked: true,
        ..token(None, 2)
    };
    let home = ClaimToken {
        home: Some(Box::new(ClaimedHome::Group(Vec::new()))),
        ..token(None, 2)
    };
    let both = ClaimToken {
        settlement_blocked: true,
        ..home.clone()
    };
    for claim in [&blocked, &home, &both] {
        for settled in [
            AttemptResult::Settled {
                evidence_id: evidence_id(),
            },
            AttemptResult::SettledWithLateMintWatch {
                evidence_id: evidence_id(),
                watch: handoff.clone(),
            },
        ] {
            let end = attempt_fields(claim, counters, settled, 70);
            assert_eq!(text(end), "debt requires qualified settlement evidence");
        }
    }
    // Evidence of a Home needs the claimed group.
    let finality = || AttemptResult::HomeGroupSettled {
        finality: Vec::new(),
    };
    for claim in [&token(None, 2), &home] {
        let end = attempt_fields(claim, counters, finality(), 70);
        assert_eq!(text(end), "home group finality evidence");
    }
}

#[test]
fn only_a_settlement_removes_the_last_error() {
    let fields = || doc! {"field": 1};
    for (status, unset) in [
        (OutboxStatus::Settled, doc! {"claim": "", "last_error": ""}),
        (OutboxStatus::Pending, doc! {"claim": ""}),
        (OutboxStatus::DeadLetter, doc! {"claim": ""}),
    ] {
        for (attempts, step) in [(2, 1_i64), (i64::MAX, 0)] {
            let expected = doc! {
                "$set": {"field": 1, "status": status.as_str()},
                "$unset": unset.clone(),
                "$inc": {"attempts": step},
            };
            assert_eq!(attempt_update(status, fields(), attempts), expected);
        }
    }
}

#[test]
fn a_later_due_time_moves_only_a_repeat() {
    let retry = |next_attempt_at_ms| AttemptResult::Retry {
        next_attempt_at_ms,
        error: AttemptError::Unavailable,
    };
    let defer = |next_attempt_at_ms| AttemptResult::DeferMintQuiescence {
        next_attempt_at_ms,
        anchor_ms: Some(3),
    };
    assert_eq!(retry(10).clamp_retry_due(20), retry(20));
    assert_eq!(retry(30).clamp_retry_due(20), retry(30));
    assert_eq!(defer(10).clamp_retry_due(20), defer(20));
    let dead = AttemptResult::DeadLetter {
        error: AttemptError::Unavailable,
    };
    assert_eq!(dead.clone().clamp_retry_due(20), dead);
}

#[test]
fn an_inventory_group_keeps_its_labels_and_numbers() {
    let group = doc! {
        "_id": {"kind": "channel_unbind", "status": "pending"},
        "count": 3_i64, "oldest_created_at_ms": 7_i64,
    };
    let read = read_inventory(&group).unwrap();
    assert_eq!(read.kind, CompensationDebtKind::ChannelUnbind);
    assert_eq!(read.status, OutboxStatus::Pending);
    assert_eq!((read.count, read.oldest_created_at_ms), (3, 7));
    let mut negative = group.clone();
    negative.insert("count", -1_i64);
    assert_eq!(text(read_inventory(&negative)), "inventory count");
    let unnamed = doc! {"count": 3_i64, "oldest_created_at_ms": 7_i64};
    assert_eq!(text(read_inventory(&unnamed)), "inventory labels");
}

#[test]
fn a_page_of_debts_names_known_shards() {
    assert!(page_is_read(&[0, 1023], 32).unwrap());
    assert!(!page_is_read(&[], 8).unwrap());
    assert!(!page_is_read(&[1], 0).unwrap());
    assert_eq!(text(page_is_read(&[1024], 33)), "outbox shard");
    assert_eq!(text(page_is_read(&[1], 33)), "outbox page size");
    assert!(known_shards(&[]).is_ok());
    assert!(known_shards(&[1023]).is_ok());
    assert_eq!(text(known_shards(&[1, 1024])), "outbox shard");
}

/// A found debt with a former claim, as the store gives it to the worker.
fn claimed_by(holder: &str, attempts: u64) -> DebtCandidate {
    let mut debt = candidate(None, DebtPayload::Channels(Vec::new()), attempts);
    debt.stored_claim = Some(Bson::from(doc! {"member": holder}));
    debt
}

#[tokio::test]
async fn a_claim_asks_the_former_holder_before_it_writes() {
    let (client, commands) = server(|name, command| match name {
        "find" => {
            let filter = command.get_document("filter").unwrap();
            match filter.get_str("_id").unwrap() {
                "ended" => found([doc! {"_id": "ended"}]),
                _ => found([]),
            }
        }
        "findAndModify" => doc! {"ok": 1, "value": {"_id": "debt", "taken": true}},
        _ => matched(1),
    })
    .await;
    let database = client.database("fixture");
    let (debts, members) = (database.collection("debts"), database.collection("members"));
    let ended = doc! {"process": "ended"};
    let rows = ClaimRows {
        debts: &debts,
        members: &members,
        ended: &ended,
    };
    let taken = |revision| DebtClaimWrite::Taken {
        row: doc! {"_id": "debt", "taken": true},
        revision,
    };
    for (holder, asked) in [("ended", true), ("alive", true), ("member", false)] {
        let debt = claimed_by(holder, 4);
        let claim = claim_debt(rows, &debt, "member", 10, 11).await;
        assert_eq!(claim.unwrap(), taken(5));
        let sent = std::mem::take(&mut *commands.lock().unwrap());
        let finds = sent.iter().filter(|command| command.contains_key("find"));
        assert_eq!(finds.count(), usize::from(asked), "{holder}");
        let write = sent.last().unwrap();
        let filter = write.get_document("query").unwrap();
        let conditions = filter.get_document("$expr").unwrap();
        let conditions = conditions.get_array("$and").unwrap();
        let takes_over = doc! {"$eq": ["$claim.member", {"$literal": "ended"}]};
        let allowed = conditions[2].as_document().unwrap().get_array("$or");
        let allowed = allowed.unwrap().contains(&Bson::Document(takes_over));
        assert_eq!(allowed, holder == "ended");
    }

    for (payload, expected) in [
        (DebtPayload::Channels(Vec::new()), false),
        (DebtPayload::Invalid(AttemptError::InvalidPayload), false),
        (DebtPayload::Invalid(AttemptError::InvalidEnvelope), true),
    ] {
        let mut debt = claimed_by("member", 4);
        debt.payload = payload;
        let claim = claim_debt(rows, &debt, "member", 10, 11).await;
        assert_eq!(claim.unwrap(), taken(5));
        let sent = std::mem::take(&mut *commands.lock().unwrap());
        let update = sent.last().unwrap().get_document("update").unwrap();
        let set = update.get_document("$set").unwrap();
        let stored = set.get_document("claim").unwrap();
        assert_eq!(stored.get_bool("invalid_metadata").unwrap(), expected);
    }

    // A debt whose counters cannot rise is closed and never claimed.
    let last = claimed_by("member", i64::MAX as u64);
    let claim = claim_debt(rows, &last, "member", 10, 11).await;
    assert_eq!(claim.unwrap(), DebtClaimWrite::Isolated);
    assert_eq!(names(&commands), ["update"]);
    commands.lock().unwrap().clear();

    // A wrong member or time sends nothing.
    let debt = claimed_by("ended", 4);
    assert!(claim_debt(rows, &debt, "", 10, 11).await.is_err());
    for (now, expires) in [(10, 10), (0, 11)] {
        let claim = claim_debt(rows, &debt, "member", now, expires).await;
        assert_eq!(text(claim), "claim lease");
    }
    assert!(commands.lock().unwrap().is_empty());
}

#[test]
fn a_claim_token_names_what_the_claimed_debt_still_needs() {
    let found = candidate(None, DebtPayload::Channels(Vec::new()), 1);
    let claimed = |payload| {
        let mut debt = candidate(None, payload, 1);
        debt.stored_claim = Some(Bson::from("claim"));
        debt.stored_effect = doc! {"kind": "channel_unbind"};
        debt
    };
    let take =
        |found: &DebtCandidate, payload| claim_token(found, claimed(payload), "member", 5, 90);
    let plain = take(&found, DebtPayload::Channels(Vec::new())).unwrap();
    assert_eq!(
        plain,
        ClaimToken {
            stored_effect: doc! {"kind": "channel_unbind", "claim": "claim"},
            ..token(None, 0)
        }
    );
    let migrated = |unobserved| DebtPayload::MigratedCredential {
        mint: None,
        key_ids: Vec::new(),
        unobserved,
    };
    assert!(take(&found, migrated(true)).unwrap().settlement_blocked);
    assert!(!take(&found, migrated(false)).unwrap().settlement_blocked);
    let home = take(&found, DebtPayload::HomeGroup(Vec::new())).unwrap();
    assert_eq!(home.home.as_deref(), Some(&ClaimedHome::Group(Vec::new())));

    let refused = |error| DebtPayload::Invalid(error);
    let (first, second) = (AttemptError::CounterExhausted, AttemptError::InvalidPayload);
    let changed = take(&found, refused(second)).unwrap();
    assert_eq!(changed.invalid(), Some(second));
    let before = candidate(None, refused(first), 1);
    assert_eq!(
        take(&before, refused(second)).unwrap().invalid(),
        Some(first)
    );

    for (discovery, reread) in [
        (AttemptError::InvalidEnvelope, second),
        (second, AttemptError::InvalidEnvelope),
    ] {
        let found = candidate(None, refused(discovery), 1);
        assert_eq!(
            take(&found, refused(reread)).unwrap().invalid(),
            Some(discovery)
        );
    }

    let unclaimed = candidate(None, DebtPayload::Channels(Vec::new()), 1);
    let lost = claim_token(&found, unclaimed, "member", 5, 90);
    assert_eq!(text(lost), "missing acquired claim");
}
