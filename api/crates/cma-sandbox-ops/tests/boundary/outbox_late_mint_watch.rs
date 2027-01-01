use bson::{doc, Bson, Document};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_sandbox_ops::outbox_late_mint_watch_rules::*;
use cma_sandbox_ops::outbox_records::late_mint_watch::{
    decode_watch_candidate, decode_watch_targets, encode_initial_watch, encode_targets,
    settled_with_watch_fields, validate_closed_watch, LateMintTargetStatus, LateMintWatchHandoff, LateMintWatchTarget,
    LATE_MINT_WATCH_FIELD,
};

fn initial_watch(settled_at_ms: i64) -> Document {
    encode_initial_watch(
        &LateMintWatchHandoff {
            targets: vec![LateMintWatchTarget {
                mint_op_id: "fixture-mint".into(),
                provider_identity: "fixture-provider".into(),
                request_digest: "a".repeat(64),
            }],
            initial_delay_ms: 10,
            horizon_ms: 100,
        },
        settled_at_ms,
    )
    .unwrap()
}

#[test]
fn writer_shaped_late_mint_watch_refuses_partial_claim_authority() {
    let initial = initial_watch(1_000);
    let mut row = doc! {
        "_id": "fixture-debt", "sandbox_id": "fixture-sandbox",
        "owner_id": "fixture-owner", "shard_id": 1, LATE_MINT_WATCH_FIELD: initial.clone(),
    };
    assert_eq!(decode_watch_candidate(&row).unwrap().claim_revision, None);

    let mut claimed = initial;
    claimed.insert("claim_revision", 1_i64);
    claimed.insert(
        "claim",
        doc! {"member": "fixture-holder", "lease_until_ms": 1_030_i64},
    );
    row.insert(LATE_MINT_WATCH_FIELD, claimed.clone());
    assert_eq!(
        decode_watch_candidate(&row).unwrap().claim_revision,
        Some(1)
    );

    let mut released = claimed.clone();
    released.remove("claim");
    released.insert("attempts", 1_i64);
    row.insert(LATE_MINT_WATCH_FIELD, released.clone());
    assert_eq!(
        decode_watch_candidate(&row).unwrap().claim_revision,
        Some(1)
    );

    released.remove("claim_revision");
    row.insert(LATE_MINT_WATCH_FIELD, released);
    assert!(matches!(
        decode_watch_candidate(&row),
        Err(WriterError::Invalid("watch claim revision missing"))
    ));

    for field in ["claim_revision", "member", "lease_until_ms"] {
        let mut malformed = claimed.clone();
        if field == "claim_revision" {
            malformed.remove(field);
        } else {
            malformed.get_document_mut("claim").unwrap().remove(field);
        }
        row.insert(LATE_MINT_WATCH_FIELD, malformed);
        assert!(matches!(
            decode_watch_candidate(&row),
            Err(WriterError::Invalid(_))
        ));
    }
}

#[test]
fn a_watch_starts_with_a_target_and_an_ordered_horizon() {
    let times = |next_patrol_at_ms, expires_at_ms| {
        Some(WatchTimes {
            next_patrol_at_ms,
            expires_at_ms,
        })
    };
    assert_eq!(new_watch_times(1, 1_000, 10, 100), times(1_010, 1_100));
    assert_eq!(new_watch_times(2, -5, 1, 1), times(-4, -4));
    let last = i64::MAX;
    assert_eq!(
        new_watch_times(1, last - 50, 10, 100),
        times(last - 40, last)
    );
    assert_eq!(new_watch_times(1, last, 10, last), times(last, last));
    for (targets, delay, horizon) in [(0, 10, 100), (1, 0, 100), (1, -1, 100), (1, 10, 9)] {
        assert_eq!(new_watch_times(targets, 1_000, delay, horizon), None);
    }
}

#[test]
fn a_damaged_handoff_or_evidence_stores_no_watch() {
    let handoff = |targets: &[&str], initial_delay_ms, horizon_ms| LateMintWatchHandoff {
        targets: targets
            .iter()
            .map(|digest| LateMintWatchTarget {
                mint_op_id: "fixture-mint".into(),
                provider_identity: "fixture-provider".into(),
                request_digest: (*digest).into(),
            })
            .collect(),
        initial_delay_ms,
        horizon_ms,
    };
    let good = "a".repeat(64);
    let error = |handoff: &LateMintWatchHandoff| match encode_initial_watch(handoff, 1_000) {
        Err(WriterError::Invalid(detail)) => detail,
        other => panic!("{other:?}"),
    };
    // The handoff is refused before its targets are read.
    assert_eq!(
        error(&handoff(&["short"], 0, 100)),
        "late mint watch handoff"
    );
    assert_eq!(error(&handoff(&[], 10, 100)), "late mint watch handoff");
    assert_eq!(
        error(&handoff(&[&good, "short"], 10, 100)),
        "prepared mint digest"
    );

    let watch = handoff(&[&good], 10, 100);
    let fields = settled_with_watch_fields("evidence", Some(&watch), 1_000).unwrap();
    let stored = fields.get_document(LATE_MINT_WATCH_FIELD).unwrap();
    assert_eq!(stored, &encode_initial_watch(&watch, 1_000).unwrap());
    assert_eq!(stored.get_i64("next_patrol_at_ms").unwrap(), 1_010);
    assert_eq!(stored.get_i64("expires_at_ms").unwrap(), 1_100);
    let bare = settled_with_watch_fields(&"e".repeat(256), None, 1_000).unwrap();
    assert!(!bare.contains_key(LATE_MINT_WATCH_FIELD));
    assert!(matches!(
        settled_with_watch_fields(&"e".repeat(257), None, 1_000),
        Err(WriterError::Invalid("settlement evidence id"))
    ));
}

#[test]
fn a_stored_watch_names_a_target() {
    assert!(!watch_has_targets(0));
    assert!(watch_has_targets(1));
    assert!(encode_targets(&[]).is_err());
    assert!(decode_watch_targets(&doc! {"targets": []}).is_err());
    assert!(decode_watch_targets(&doc! {}).is_err());
    let targets = decode_watch_targets(&initial_watch(1_000)).unwrap();
    assert_eq!(
        Some(&encode_targets(&targets).unwrap()),
        initial_watch(1_000).get("targets")
    );
}

#[test]
fn only_an_active_watch_is_patrolled() {
    assert!(watch_is_active("active"));
    for status in ["", "Active", "revoked", "exhausted"] {
        assert!(!watch_is_active(status));
    }
}

#[test]
fn a_revision_is_missing_only_before_the_first_claim() {
    use WatchRevision::{Claimed, Malformed, Missing, Unclaimed};
    assert_eq!(watch_revision(0, None, false), Unclaimed);
    assert_eq!(watch_revision(1, None, false), Missing);
    assert_eq!(watch_revision(0, None, true), Missing);
    for (attempts, claimed) in [(0, false), (4, false), (4, true)] {
        assert_eq!(watch_revision(attempts, Some(1), claimed), Claimed(1));
        assert_eq!(watch_revision(attempts, Some(0), claimed), Malformed);
        assert_eq!(watch_revision(attempts, Some(-1), claimed), Malformed);
    }
}

#[test]
fn a_claim_ends_above_zero() {
    assert!(!watch_claim_lease(-1));
    assert!(!watch_claim_lease(0));
    assert!(watch_claim_lease(1));
}

#[test]
fn the_revoked_keys_are_exactly_those_of_the_targets() {
    assert!(revoked_keys_agree(&["b", "a", "b"], &["a", "b"]));
    for (stored, expected) in [
        (vec!["a"], vec!["a", "b"]),
        (vec!["a", "b"], vec!["a"]),
        (vec!["a", " "], vec!["a"]),
        (vec!["A"], vec!["a"]),
        (vec!["c", "a"], vec!["b", "a"]),
        (vec![], vec!["a"]),
        (vec!["a"], vec![]),
        (vec![], vec![]),
    ] {
        assert!(!revoked_keys_agree(&stored, &expected));
    }
}

#[test]
fn one_exhausted_target_is_found_anywhere() {
    let target = |exhausted| EndedTarget {
        closed: true,
        exhausted,
    };
    assert!(any_target_exhausted(&[target(true), target(false)]));
    assert!(any_target_exhausted(&[target(false), target(true)]));
    assert!(!any_target_exhausted(&[target(false), target(false)]));
    assert!(!any_target_exhausted(&[]));
}

#[test]
fn a_watch_closes_only_with_its_complete_evidence() {
    let target = |closed, exhausted| EndedTarget { closed, exhausted };
    let (done, revoked) = (target(true, true), target(true, false));
    let all = [done, done];
    let watch = EndedWatch {
        claimed: false,
        created_at_ms: 1,
        expires_at_ms: 9,
        targets: &all,
        end: WatchEnd::Exhausted { at_ms: 9 },
    };
    let ended = |targets: &[EndedTarget], end| {
        closed_watch(EndedWatch {
            targets,
            end,
            ..watch
        })
    };
    let revoked_at = |in_time, same_keys| WatchEnd::Revoked { in_time, same_keys };
    assert!(closed_watch(watch));
    assert!(!closed_watch(EndedWatch {
        claimed: true,
        ..watch
    }));
    assert!(!closed_watch(EndedWatch {
        created_at_ms: 9,
        ..watch
    }));
    assert!(!ended(&[], watch.end));
    assert!(!ended(&all, WatchEnd::Exhausted { at_ms: 8 }));
    assert!(!ended(&[done, revoked], watch.end));
    assert!(!ended(&[revoked, done], watch.end));
    assert!(!ended(&[target(false, true), done], watch.end));
    assert!(!ended(&[done, target(false, true)], watch.end));
    assert!(ended(&[revoked], revoked_at(true, true)));
    assert!(!ended(&[revoked], revoked_at(false, true)));
    assert!(!ended(&[revoked], revoked_at(true, false)));
    assert!(ended(&[revoked, done], revoked_at(true, true)));
    assert!(!ended(&[revoked, done], revoked_at(false, true)));
}

fn ended_watch(targets: &[(&str, &[&str])], end: Document) -> Document {
    let targets: Vec<Bson> = targets
        .iter()
        .map(|(status, revoked)| {
            Bson::Document(doc! {
                "mint_op_id": "fixture-mint", "provider_identity": "fixture-provider",
                "request_digest": "a".repeat(64), "status": *status,
                "observed_key_ids": [], "revoked_key_ids": revoked.to_vec(),
            })
        })
        .collect();
    let mut watch = doc! {"targets": targets, "created_at_ms": 1_i64, "expires_at_ms": 9_i64};
    watch.extend(end);
    watch
}

#[test]
fn only_exhaustion_requires_the_horizon() {
    assert!(target_was_exhausted(LateMintTargetStatus::Exhausted));
    assert!(!target_was_exhausted(LateMintTargetStatus::Revoked));
    assert!(!target_was_exhausted(LateMintTargetStatus::Active));
    let revoked = ("revoked", &["k"][..]);
    let exhausted = ("exhausted", &[][..]);
    let wrong_end = ended_watch(&[revoked], doc! {"status": "exhausted", "exhausted_at_ms": 9_i64});
    assert!(!validate_closed_watch(&wrong_end));
    for targets in [[revoked, exhausted], [exhausted, revoked]] {
        let mut watch = ended_watch(&targets, doc! {
            "status": "revoked", "revoked_at_ms": 8_i64, "revoked_keys": ["k"],
        });
        assert!(!validate_closed_watch(&watch));
        watch.insert("revoked_at_ms", 9_i64);
        assert!(validate_closed_watch(&watch));
    }
}

#[test]
fn only_a_stored_end_selects_its_evidence() {
    assert_eq!(stored_watch_end("exhausted"), StoredWatchEnd::Exhausted);
    assert_eq!(stored_watch_end("revoked"), StoredWatchEnd::Revoked);
    let mut watch = ended_watch(&[("exhausted", &[])], doc! {
        "status": "exhausted", "exhausted_at_ms": 9_i64,
    });
    assert!(validate_closed_watch(&watch));
    for label in ["active", "unknown", "Exhausted", "revoked ", ""] {
        assert_eq!(stored_watch_end(label), StoredWatchEnd::Unknown);
        watch.insert("status", label);
        assert!(!validate_closed_watch(&watch));
    }
    watch.insert("status", "revoked");
    assert!(!validate_closed_watch(&watch));
}

#[test]
fn a_damaged_ended_watch_stays_open() {
    let exhausted = doc! {"status": "exhausted", "exhausted_at_ms": 9_i64};
    let closed = ended_watch(&[("exhausted", &[])], exhausted.clone());
    assert!(validate_closed_watch(&closed));
    for field in [
        "status",
        "targets",
        "created_at_ms",
        "expires_at_ms",
        "exhausted_at_ms",
    ] {
        let mut damaged = closed.clone();
        damaged.remove(field);
        assert!(!validate_closed_watch(&damaged), "{field} missing");
        damaged.insert(field, "9");
        assert!(!validate_closed_watch(&damaged), "{field} of another type");
    }
    for claim in [Bson::Null, Bson::Document(doc! {})] {
        let mut claimed = closed.clone();
        claimed.insert("claim", claim);
        assert!(!validate_closed_watch(&claimed));
    }
    let open = ended_watch(&[("exhausted", &[]), ("active", &[])], exhausted);
    assert!(!validate_closed_watch(&open));

    let targets: &[(&str, &[&str])] = &[("revoked", &["k2", "k1"]), ("revoked", &["k1"])];
    let revoked = |keys: Bson| {
        ended_watch(
            targets,
            doc! {"status": "revoked", "revoked_at_ms": 5_i64, "revoked_keys": keys},
        )
    };
    let list = |keys: &[&str]| Bson::from(keys.to_vec());
    assert!(validate_closed_watch(&revoked(list(&["k1", "k2"]))));
    assert!(validate_closed_watch(&revoked(list(&["k2", "k1", "k2"]))));
    for keys in [
        list(&["k1"]),
        list(&["k1", "k2", "k3"]),
        list(&["k1", "k2", " "]),
        list(&[]),
        Bson::Null,
        Bson::from(vec![Bson::from("k1"), Bson::from("k2"), Bson::Int32(7)]),
    ] {
        assert!(!validate_closed_watch(&revoked(keys)));
    }
    let mut late = revoked(list(&["k1", "k2"]));
    late.insert("revoked_at_ms", 0_i64);
    assert!(!validate_closed_watch(&late));
}
