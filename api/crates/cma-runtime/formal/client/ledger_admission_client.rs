use cma_runtime::enforcement::{ReplayAdmission, ReplayIdentity};
use cma_runtime::ledger_admission::*;
use vstd::prelude::*;

verus! {

pub fn check_observed_ledger_replay(stored: ReplayIdentity, offered: ReplayIdentity, prior: [i64; 2], current: [i64; 2]) {
    let plan = observed_ledger_replay(stored, offered, prior, current);
    assert(plan is Current ==> prior@[0] == current@[0] && prior@[1] == current@[1]); // checks observed_ledger_replay_rule with ledger_admission_client::check_observed_ledger_replay in ledger_admission::replay_observes_both_parent_barriers
    let recorded = ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 0 };
    let same = ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 0 };
    let choice = observed_ledger_replay(recorded, same, [9i64, 4i64], [9i64, 4i64]);
    assert(choice is Current);
    let recorded = ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 0 };
    let changed = ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 2 };
    let choice = observed_ledger_replay(recorded, changed, [9i64, 4i64], [8i64, 4i64]);
    assert(choice is Mismatch);
}

pub fn check_replay_receiver_plan(generation: &[u8], boot: &str) {
    let retain = replay_receiver_plan(false, b"ordinary", 4, 4,
        (generation, Some(boot)), (generation, Some(boot)));
    let refuse = replay_receiver_plan(false, b"ordinary", 4, 4,
        (generation, Some(boot)), (generation, None));
    assert(refuse is Refuse); // checks replay_receiver_plan_rule with ledger_admission_client::check_replay_receiver_plan in ledger_admission::receiver_plan_checks_generation_and_boot
    assert(retain is Retain);
    let empty: &[u8] = &[];
    let advanced: &[u8] = &[1u8];
    assert(empty@.len() == 0 && advanced@.len() == 1);
    let home = replay_receiver_plan(false, b"ordinary", 4, 4, (empty, None), (empty, None));
    let stale = replay_receiver_plan(false, b"ordinary", 4, 4, (empty, None), (advanced, None));
    assert(home is Retain);
    assert(stale is Refuse);
}

pub fn check_ledger_admission_rank(stored: i64, returned: i64) {
    let row = Some(receipt(stored));
    let admission = observed_receipt_admission(&row);
    let replay = admission.rank(returned);
    assert(replay == stored); // checks ledger_admission_rank_rule with ledger_admission_client::check_ledger_admission_rank in ledger_admission::admission_rank_uses_the_stored_row_on_replay
    let missing = None;
    let fresh = observed_receipt_admission(&missing).rank(37);
    assert(fresh == 37);
}

pub fn check_observed_receipt_admission() {
    let stored = Some(receipt(11));
    let observed = observed_receipt_admission(&stored);
    let missing = None;
    let fresh = observed_receipt_admission(&missing);
    let ghost exact = match (observed, &stored) {
        (ReceiptAdmission::Replay(receipt), Some(expected)) => *receipt == *expected,
        _ => false,
    };
    assert(exact && fresh is Fresh); // checks observed_receipt_admission_rule with ledger_admission_client::check_observed_receipt_admission in ledger_admission::admission_rank_uses_the_stored_row_on_replay
}

fn receipt(rank: i64) -> (row: StoredReceipt)
    ensures row.rank == rank,
{
    StoredReceipt {
        scope: String::new(),
        action: String::new(),
        origin: Vec::new(),
        fingerprint: Vec::new(),
        parents: [3, 7],
        generation: Vec::new(),
        boot_id: None,
        rank,
        descendants: 0,
        state: 1,
    }
}

}
