//! The patrol of late mint watches: what it reads, claims and ends.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::outbox_watch_storage::{OwnerWatches, WatchFinish, WatchRows, WatchedRow};
use cma_sandbox_ops::outbox_late_mint_patrol_rules::*;
use cma_sandbox_ops::outbox_late_mint_watch_rules::EndedTarget;
use cma_sandbox_ops::outbox_records::late_mint_patrol::*;
use cma_sandbox_ops::outbox_records::late_mint_watch::{
    decode_watch_candidate, encode_initial_watch, encode_targets, LateMintTargetStatus,
    LateMintWatchClaim, LateMintWatchHandoff, LateMintWatchOutcome, LateMintWatchTarget,
    LateMintWatchTargetState,
};
use cma_sandbox_ops::outbox_rules::AttemptError;
use cma_sandbox_ops::outbox_shared_values::{SettlementGate, WriteDisposition};
use cma_types::OutboxStatus;

use super::scripted_server::{found, matched, names, server};

#[test]
fn the_next_claim_counts_one_further() {
    use NextWatchRevision::{Claim, Exhausted, Missing};
    assert_eq!(next_watch_revision(None, 0, false, false), Claim(1));
    for (attempts, claim, revision) in [(1, false, false), (0, true, false), (0, false, true)] {
        assert_eq!(
            next_watch_revision(None, attempts, claim, revision),
            Missing
        );
        assert_eq!(
            next_watch_revision(Some(4), attempts, claim, revision),
            Claim(5)
        );
    }
    assert_eq!(
        next_watch_revision(Some(i64::MAX - 1), 0, true, true),
        Claim(i64::MAX)
    );
    assert_eq!(
        next_watch_revision(Some(i64::MAX), 0, true, true),
        Exhausted
    );
}

#[test]
fn a_revoked_watch_has_a_key_and_no_open_target() {
    let target = |closed, exhausted| EndedTarget { closed, exhausted };
    assert!(watch_ends_revoked(
        1,
        &[target(true, false), target(true, true)]
    ));
    assert!(!watch_ends_revoked(0, &[target(true, false)]));
    for open in 0..3 {
        let mut targets = [target(true, false); 3];
        targets[open].closed = false;
        assert!(!watch_ends_revoked(1, &targets));
    }
}

#[test]
fn an_exhausted_watch_records_no_key_at_all() {
    let empty = EmptyTarget {
        exhausted: true,
        observed_keys: 0,
        revoked_keys: 0,
    };
    assert!(watch_ends_exhausted(&[empty, empty]));
    let others = [
        EmptyTarget {
            exhausted: false,
            ..empty
        },
        EmptyTarget {
            observed_keys: 1,
            ..empty
        },
        EmptyTarget {
            revoked_keys: 1,
            ..empty
        },
    ];
    for other in others {
        for at in 0..3 {
            let mut targets = [empty; 3];
            targets[at] = other;
            assert!(!watch_ends_exhausted(&targets));
        }
    }
}

#[test]
fn every_open_watch_holds_the_erasure_in_order() {
    assert_eq!(open_watches(&[false, true, false]), [0, 2]);
    assert_eq!(open_watches(&[true, true]), [0_usize; 0]);
    let row = |key: &str, closed| WatchedRow {
        debt_key: key.into(),
        closed,
    };
    let gate = SettlementGate {
        missing: vec!["absent".into()],
        unresolved: vec!["unsettled".into()],
    };
    let watches = OwnerWatches {
        rows: vec![row("b", false), row("c", true), row("a", false)],
        companions: vec![row("e", true), row("d", false)],
    };
    let gate = erasure_gate(gate, watches);
    assert_eq!(gate.unresolved, ["unsettled", "b", "a", "d"]);
    assert_eq!(gate.missing, ["absent"]);
    // A row without a watch holds nothing. A watch that is no document is never closed.
    assert!(watch_is_closed(&doc! {"_id": "a"}));
    assert!(!watch_is_closed(
        &doc! {"_id": "a", "late_mint_watch": null}
    ));
    assert!(!watch_is_closed(&doc! {"late_mint_watch": "closed"}));
    assert!(!watch_is_closed(&doc! {"late_mint_watch": {}}));
}

#[test]
fn only_absence_or_a_proved_end_closes_a_watch() {
    assert!(stored_watch_closed(None));
    assert!(!stored_watch_closed(Some(None)));
    assert!(!stored_watch_closed(Some(Some(false))));
    assert!(stored_watch_closed(Some(Some(true))));
    let row = doc! {"_id": "a"};
    assert!(watch_is_closed(&row));
    for value in [
        Bson::Null,
        Bson::String("closed".into()),
        Bson::Document(doc! {}),
    ] {
        let mut present = row.clone();
        present.insert("late_mint_watch", value);
        assert!(!watch_is_closed(&present));
    }
    let mut watch = watched("a")
        .get_document("late_mint_watch")
        .unwrap()
        .clone();
    watch.insert("status", "exhausted");
    watch.insert("exhausted_at_ms", 100_i64);
    let targets = watch.get_array_mut("targets").unwrap();
    targets[0]
        .as_document_mut()
        .unwrap()
        .insert("status", "exhausted");
    let mut present = row.clone();
    present.insert("late_mint_watch", watch.clone());
    assert!(watch_is_closed(&present));
    watch.remove("exhausted_at_ms");
    present.insert("late_mint_watch", watch);
    assert!(!watch_is_closed(&present));
}

fn target(
    status: LateMintTargetStatus,
    observed: &[&str],
    revoked: &[&str],
) -> LateMintWatchTargetState {
    let keys = |keys: &[&str]| keys.iter().map(|key| key.to_string()).collect();
    LateMintWatchTargetState {
        mint_op_id: "mint".into(),
        provider_identity: "provider".into(),
        request_digest: "a".repeat(64),
        status,
        observed_key_ids: keys(observed),
        revoked_key_ids: keys(revoked),
    }
}

fn refusal(outcome: LateMintWatchOutcome) -> &'static str {
    match watch_finish(outcome, 10) {
        Err(WriterError::Invalid(text)) => text,
        other => panic!("expected a refusal: {other:?}"),
    }
}

#[test]
fn each_end_of_a_patrol_has_its_own_evidence() {
    use LateMintTargetStatus::{Active, Exhausted, Revoked};
    let (active, revoked) = (
        target(Active, &["key"], &[]),
        target(Revoked, &[], &["key"]),
    );
    let exhausted = target(Exhausted, &[], &[]);
    let active_without_keys = target(Active, &[], &[]);
    let stored = |targets: &[LateMintWatchTargetState]| encode_targets(targets).unwrap();

    for (targets, after_horizon) in [
        (vec![revoked.clone()], false),
        (vec![revoked.clone(), exhausted.clone()], true),
        (vec![exhausted.clone(), revoked.clone()], true),
    ] {
        let outcome = LateMintWatchOutcome::Revoked {
            targets: targets.clone(),
            revoked_keys: vec!["key".into()],
        };
        let expected = WatchFinish::Revoked {
            targets: stored(&targets),
            revoked_keys: vec!["key".into()],
            after_horizon,
        };
        assert_eq!(
            watch_finish(outcome, 10).unwrap(),
            (expected, OutboxStatus::Settled)
        );
    }
    for (targets, revoked_keys) in [
        (vec![revoked.clone()], vec![]),
        (vec![revoked.clone(), active.clone()], vec!["key".into()]),
    ] {
        let outcome = LateMintWatchOutcome::Revoked {
            targets,
            revoked_keys,
        };
        assert_eq!(refusal(outcome), "unclosed target in revoked watch");
    }

    let outcome = LateMintWatchOutcome::Exhausted {
        targets: vec![exhausted.clone()],
    };
    let expected = WatchFinish::Exhausted {
        targets: stored(std::slice::from_ref(&exhausted)),
    };
    assert_eq!(
        watch_finish(outcome, 10).unwrap(),
        (expected, OutboxStatus::Settled)
    );
    for other in [&active, &active_without_keys, &revoked] {
        let targets = vec![exhausted.clone(), other.clone()];
        let outcome = LateMintWatchOutcome::Exhausted { targets };
        assert_eq!(refusal(outcome), "unclosed target in exhausted watch");
    }
    let nothing = LateMintWatchOutcome::Exhausted { targets: vec![] };
    assert_eq!(refusal(nothing), "late mint watch targets");

    let retry = |targets, next_patrol_at_ms, last_error| LateMintWatchOutcome::Reschedule {
        targets,
        next_patrol_at_ms,
        last_error,
    };
    for (targets, error) in [
        (None, None),
        (Some(vec![active.clone()]), Some(AttemptError::Unavailable)),
    ] {
        let expected = WatchFinish::Rescheduled {
            targets: targets.as_deref().map(|targets| stored(targets)),
            next_patrol_at_ms: 11,
            last_error: error.map(|error: AttemptError| error.as_str()),
        };
        assert_eq!(
            watch_finish(retry(targets, 11, error), 10).unwrap(),
            (expected, OutboxStatus::Pending)
        );
    }
    assert_eq!(refusal(retry(None, 10, None)), "watch retry due time");
    assert!(matches!(stored(&[active]), Bson::Array(_)));
}

/// The stored row of a settled debt with a fresh watch of one target.
fn watched(key: &str) -> Document {
    let handoff = LateMintWatchHandoff {
        targets: vec![LateMintWatchTarget {
            mint_op_id: "mint".into(),
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        }],
        initial_delay_ms: 10,
        horizon_ms: 100,
    };
    doc! {
        "_id": key, "sandbox_id": "sandbox", "owner_id": "owner", "shard_id": 9_i32,
        "status": "settled", "late_mint_watch": encode_initial_watch(&handoff, 0).unwrap(),
    }
}

#[tokio::test]
async fn a_damaged_watch_does_not_hide_the_others() {
    let (client, commands) = server(|_, _| {
        let mut damaged = watched("a");
        damaged.insert("late_mint_watch", "damaged");
        found([damaged, watched("b")])
    })
    .await;
    let debts = client.database("fixture").collection("outbox_debts");
    let rows = WatchRows { debts: &debts };
    let due = due_watches(rows, &[9], 10, 32).await.unwrap();
    let keys: Vec<_> = due.iter().map(|watch| watch.debt_key.as_str()).collect();
    assert_eq!(keys, ["b"]);
    assert_eq!(names(&commands), ["find"]);

    // A page that is refused or empty asks nothing.
    commands.lock().unwrap().clear();
    let refused = |page: Result<Vec<_>, WriterError>| match page {
        Err(WriterError::Invalid(text)) => text,
        other => panic!("expected a refusal: {other:?}"),
    };
    assert_eq!(
        refused(due_watches(rows, &[1024], 10, 33).await),
        "outbox shard"
    );
    assert_eq!(
        refused(due_watches(rows, &[9], 10, 33).await),
        "outbox page size"
    );
    for (shards, limit) in [(&[9][..], 0), (&[], 8)] {
        assert_eq!(due_watches(rows, shards, 10, limit).await.unwrap(), []);
    }
    assert!(commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_patrol_writes_only_under_its_own_claim() {
    let (client, commands) = server(|name, command| match name {
        "findAndModify" => {
            let filter = command.get_document("query").unwrap();
            match filter.get_str("_id").unwrap() {
                "lost" => doc! {"ok": 1, "value": Bson::Null},
                key => doc! {"ok": 1, "value": {"_id": key}},
            }
        }
        _ => {
            let update = command.get_array("updates").unwrap()[0].as_document();
            let filter = update.unwrap().get_document("q").unwrap();
            matched(i32::from(filter.get_str("_id").unwrap() != "lost"))
        }
    })
    .await;
    let debts = client.database("fixture").collection("outbox_debts");
    let rows = WatchRows { debts: &debts };
    let watch = decode_watch_candidate(&watched("debt")).unwrap();
    let claim = claim_watch(rows, &watch, "member", 10, 20).await.unwrap();
    let claim = claim.unwrap();
    assert_eq!(
        claim,
        LateMintWatchClaim {
            debt_key: "debt".into(),
            member: "member".into(),
            revision: 1,
            lease_until_ms: 20,
        }
    );
    let lost = decode_watch_candidate(&watched("lost")).unwrap();
    assert_eq!(
        claim_watch(rows, &lost, "member", 10, 20).await.unwrap(),
        None
    );

    // A wrong member, a claim without time, an early patrol and a last revision ask nothing.
    commands.lock().unwrap().clear();
    let text = |claim: Result<Option<LateMintWatchClaim>, WriterError>| match claim {
        Err(WriterError::Invalid(text)) => text,
        other => panic!("expected a refusal: {other:?}"),
    };
    assert!(claim_watch(rows, &watch, "", 10, 20).await.is_err());
    for (now, until) in [(10, 10), (9, 20)] {
        let claim = claim_watch(rows, &watch, "member", now, until).await;
        assert_eq!(text(claim), "watch claim lease");
    }
    let mut last = watch.clone();
    last.claim_revision = Some(i64::MAX as u64);
    let claimed = claim_watch(rows, &last, "member", 10, 20).await;
    assert_eq!(text(claimed), "watch claim revision exhausted");
    let mut unnumbered = watch.clone();
    unnumbered.attempts = 1;
    let claimed = claim_watch(rows, &unnumbered, "member", 10, 20).await;
    assert_eq!(text(claimed), "watch claim revision missing");
    assert!(commands.lock().unwrap().is_empty());

    let targets = [target(LateMintTargetStatus::Active, &["key"], &[])];
    let again = || LateMintWatchOutcome::Reschedule {
        targets: None,
        next_patrol_at_ms: 99,
        last_error: None,
    };
    let other = LateMintWatchClaim {
        debt_key: "lost".into(),
        ..claim.clone()
    };
    for (claim, now, written) in [
        (&claim, 19, WriteDisposition::Applied(OutboxStatus::Pending)),
        (&other, 19, WriteDisposition::Superseded),
        // At its end a claim writes nothing more.
        (&claim, 20, WriteDisposition::Superseded),
    ] {
        let sent = usize::from(now < 20);
        let seen = persist_observed_keys(rows, claim, &targets, now).await;
        assert_eq!(seen.unwrap(), written);
        assert_eq!(
            finish_watch(rows, claim, again(), now).await.unwrap(),
            written
        );
        assert_eq!(names(&commands).len(), 2 * sent);
        commands.lock().unwrap().clear();
    }
}
