use cma_core_store::turn_timeout_publication::{competing_command_read, parent_write};
use cma_sandbox_domain::status::SandboxStatus;
use mongodb::bson::doc;

#[test]
fn parent_write_checks_exact_owner_status_and_revision() {
    use SandboxStatus::*;

    let last_revision = i64::MAX as u64;
    for status in [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Failed,
    ] {
        assert_eq!(
            parent_write("sbx-a", last_revision, "owner-a", "owner-a", status),
            Some((
                doc! {"_id": "sbx-a", "revision": i64::MAX},
                doc! {"$inc": {"turn_policy_parent_fence": 1_i64}},
            )),
        );
    }
    for status in [Retiring, Retired] {
        assert!(parent_write("sbx-a", 7, "owner-a", "owner-a", status).is_none());
    }
    assert!(parent_write("sbx-a", 7, "owner-a", "owner-b", Active).is_none());
    assert!(parent_write("sbx-a", last_revision + 1, "owner-a", "owner-a", Active).is_none());
}

#[test]
fn competing_read_preserves_nonmessage_exclusion() {
    assert_eq!(
        competing_command_read("agt-a", "cmd-a"),
        (
            doc! {
                "agent_id": "agt-a",
                "_id": {"$ne": "cmd-a"},
                "status": {"$in": ["queued", "in_progress", "waiting_action"]},
                "record.receipt.envelope.command.type": {"$ne": "message"},
            },
            doc! {"_id": 1},
        ),
    );
}

#[test]
fn receipt_retains_exact_bson_and_numeric_refusals() {
    use cma_core_store::turn_timeout_publication::{receipt_document, receipt_matches};
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::Bson;

    let exact = doc! {
        "version": 1_i32,
        "action_id": "update-a",
        "fingerprint": "fingerprint-a",
        "agent_id": "agt-a",
        "turn_sequence": i64::MAX,
    };
    let last =
        receipt_document("update-a", "fingerprint-a", "agt-a", Some(i64::MAX as u64)).unwrap();
    assert_eq!(last, exact);
    assert!(receipt_matches(&Bson::Document(exact.clone()), &last));
    assert!(!receipt_matches(&Bson::Null, &last));

    let mut wrong_version_width = exact.clone();
    wrong_version_width.insert("version", 1_i64);
    let mut changed = exact.clone();
    changed.insert("fingerprint", "different");
    let mut missing = exact.clone();
    missing.remove("agent_id");
    let mut extra = exact;
    extra.insert("unexpected", true);
    for invalid in [wrong_version_width, changed, missing, extra] {
        assert!(!receipt_matches(&Bson::Document(invalid), &last));
    }

    assert!(matches!(
        receipt_document("update-a", "fingerprint-a", "agt-a", None),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        receipt_document("update-a", "fingerprint-a", "agt-a", Some(i64::MAX as u64 + 1)),
        Err(SandboxStoreError::Corrupt(message)) if message == "turn policy sequence exceeds the BSON integer range"
    ));
}

#[test]
fn settlement_commit_requires_readback_only_when_unknown() {
    use cma_core_store::turn_timeout_publication::rules::{
        commit_action, confirm_commit, CommitAction, ConfirmationFailure,
    };
    use cma_kit_mongo::transactions::CommitResolution;

    assert_eq!(
        commit_action::<&str>(CommitResolution::Committed),
        CommitAction::Published,
    );
    assert_eq!(
        commit_action(CommitResolution::Retry("stale revision")),
        CommitAction::Conflict,
    );
    assert_eq!(
        commit_action(CommitResolution::Unknown("reply missing")),
        CommitAction::CheckReceipt,
    );
    assert_eq!(
        commit_action(CommitResolution::Failed("cannot commit")),
        CommitAction::Failed("cannot commit"),
    );
    assert_eq!(confirm_commit::<&str>(Ok(true)), Ok(()));
    assert_eq!(
        confirm_commit::<&str>(Ok(false)),
        Err(ConfirmationFailure::Unconfirmed(
            "turn policy commit outcome unconfirmed"
        )),
    );
    assert_eq!(
        confirm_commit::<&str>(Err("stored receipt conflicts")),
        Err(ConfirmationFailure::Read("stored receipt conflicts")),
    );
}

#[test]
fn receipt_update_requires_the_exact_command_and_absent_markers() {
    use cma_core_store::turn_timeout_publication::{command_row_open, receipt_update};

    assert!(command_row_open(&doc! {"_id": "cmd-a"}));
    assert!(!command_row_open(&doc! {"turn_policy_publication": null}));
    assert!(!command_row_open(&doc! {"channel_history_seal": null}));
    assert!(!command_row_open(
        &doc! {"turn_policy_publication": {}, "channel_history_seal": {}}
    ));

    let receipt = doc! {"action_id": "update-a"};
    assert_eq!(
        receipt_update("cmd-a", i64::MAX as u64, receipt.clone()),
        Some((
            doc! {"_id": "cmd-a", "revision": i64::MAX, "turn_policy_publication": {"$exists": false}},
            doc! {"$set": {"turn_policy_publication": {"action_id": "update-a"}}},
        )),
    );
    assert!(receipt_update("cmd-a", i64::MAX as u64 + 1, receipt).is_none());
}

#[test]
fn a_settling_command_needs_its_own_record_and_no_marker() {
    use cma_core_store::turn_timeout_publication::rules::command_current;

    let current = |stored: &u8, receipt, seal| {
        command_current(stored, &4, |left, right| left == right, receipt, seal)
    };
    assert!(current(&4, false, false));
    assert!(!current(&5, false, false));
    assert!(!current(&4, true, false));
    assert!(!current(&4, false, true));
}

#[test]
fn a_receipt_confirms_only_its_own_failed_command() {
    use cma_core_store::turn_timeout_publication::receipt_confirmed;
    use layer2_core::sandbox::agent_io::AgentResponseStatus::*;
    use mongodb::bson::Bson;

    let expected = doc! {"version": 1_i32, "action_id": "update-a"};
    let stored = Bson::Document(expected.clone());
    assert!(receipt_confirmed(&stored, &expected, || Some(Failed)));
    for status in [Queued, InProgress, WaitingAction, Completed, Cancelled] {
        assert!(!receipt_confirmed(&stored, &expected, || Some(status)));
    }
    assert!(!receipt_confirmed(&stored, &expected, || None));
    for changed in [
        Bson::Document(doc! {"version": 1_i64, "action_id": "update-a"}),
        Bson::Document(doc! {"version": 1_i32, "action_id": "update-b"}),
        Bson::Null,
    ] {
        assert!(!receipt_confirmed(&changed, &expected, || {
            panic!("the command is decoded only behind its own receipt")
        }));
    }
}
