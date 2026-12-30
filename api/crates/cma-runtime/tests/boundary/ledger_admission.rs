use cma_runtime::enforcement::{ReplayAdmission, ReplayIdentity};
use cma_runtime::ledger_admission::{
    observed_ledger_replay, observed_receipt_admission, replay_receiver_plan, ReceiptAdmission,
    ReplayReceiver, StoredReceipt,
};

#[test]
fn replay_observes_both_parent_barriers() {
    let row = |descendants| ReplayIdentity {
        scope: b"scope",
        action: b"action",
        origin: b"origin",
        fingerprint: b"fingerprint",
        descendants,
    };
    for changed in [[5, 7], [4, 8], [5, 8]] {
        assert_eq!(
            observed_ledger_replay(row(0), row(0), [4, 7], changed),
            ReplayAdmission::Superseded,
        );
        assert_eq!(
            observed_ledger_replay(row(0), row(2), [4, 7], changed),
            ReplayAdmission::Mismatch,
        );
    }
    assert_eq!(
        observed_ledger_replay(row(0), row(0), [4, 7], [4, 7]),
        ReplayAdmission::Current,
    );
}

#[test]
fn receiver_plan_checks_generation_and_boot() {
    use ReplayReceiver::{Rebind, Refuse, Retain};

    let home = (b"a".as_slice(), None);
    let boot = (b"a".as_slice(), Some("old"));
    let next = (b"b".as_slice(), Some("new"));
    assert_eq!(
        replay_receiver_plan(false, b"ordinary", 4, 4, home, home),
        Retain
    );
    assert_eq!(
        replay_receiver_plan(true, b"bootstrap", 4, 4, boot, boot),
        Retain
    );
    assert_eq!(
        replay_receiver_plan(true, b"bootstrap", 5, 4, boot, next),
        Rebind
    );
    assert_eq!(
        replay_receiver_plan(true, b"restore_and_reopen_batch", 5, 4, boot, next),
        Rebind
    );
    assert_eq!(
        replay_receiver_plan(true, b"bootstrap", 4, 4, boot, next),
        Refuse
    );
    assert_eq!(
        replay_receiver_plan(true, b"bootstrap", 5, 4, next, boot),
        Refuse
    );
    assert_eq!(
        replay_receiver_plan(true, b"bootstrap", 5, 4, boot, home),
        Refuse
    );
    assert_eq!(
        replay_receiver_plan(true, b"other", 5, 4, boot, next),
        Refuse
    );
    assert_eq!(
        replay_receiver_plan(false, b"bootstrap", 5, 4, boot, next),
        Refuse
    );
}

#[test]
fn admission_rank_uses_the_stored_row_on_replay() {
    for rank in [11, 0] {
        let observed = Some(StoredReceipt {
            scope: "scope".into(),
            action: "mutate".into(),
            origin: vec![1],
            fingerprint: vec![2],
            parents: [3, 7],
            generation: vec![5],
            boot_id: Some("boot".into()),
            rank,
            descendants: 0,
            state: 1,
        });
        let admission = observed_receipt_admission(&observed);
        let ReceiptAdmission::Replay(receipt) = admission else {
            panic!("the observed receipt must be replayed");
        };
        assert!(std::ptr::eq(receipt, observed.as_ref().unwrap()));
        assert_eq!(admission.rank(37), rank);
    }
    let missing = observed_receipt_admission(&None);
    assert!(matches!(missing, ReceiptAdmission::Fresh));
    assert_eq!(missing.rank(37), 37);
}
