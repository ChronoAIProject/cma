use crate::enforcement::{receiver_reexecution_rule, same_bytes};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn observed_ledger_replay_rule(
    stored: ReplayIdentity<'_>, offered: ReplayIdentity<'_>,
    recorded_parents: [i64; 2], current_parents: [i64; 2], result: ReplayAdmission,
) -> bool {
    let identity = same_bytes(stored.scope@, offered.scope@) && same_bytes(stored.action@, offered.action@)
        && same_bytes(stored.origin@, offered.origin@) && same_bytes(stored.fingerprint@, offered.fingerprint@)
        && stored.descendants == offered.descendants;
    let parents = recorded_parents@[0] == current_parents@[0]
        && recorded_parents@[1] == current_parents@[1];
    &&& (result == ReplayAdmission::Mismatch <==> !identity)
    &&& (result == ReplayAdmission::Superseded <==> identity && !parents)
    &&& (result == ReplayAdmission::Current <==> identity && parents)
}

pub open spec fn same_receiver_binding(prior: (&[u8], Option<&str>), next: (&[u8], Option<&str>)) -> bool {
    &&& same_bytes(prior.0@, next.0@)
    &&& prior.1.is_some() == next.1.is_some()
    &&& (prior.1.is_some() ==> same_bytes(prior.1.unwrap().spec_bytes(), next.1.unwrap().spec_bytes()))
}

pub open spec fn replay_receiver_plan_rule(
    sandbox: bool, action: Seq<u8>, accepted: u64, current: u64,
    prior: (&[u8], Option<&str>), next: (&[u8], Option<&str>), plan: ReplayReceiver,
) -> bool {
    let same = same_receiver_binding(prior, next);
    let successor = receiver_reexecution_rule(sandbox, action, accepted, current, prior, next, true);
    &&& (plan == ReplayReceiver::Retain <==> same)
    &&& (plan == ReplayReceiver::Rebind <==> !same && successor)
    &&& (plan == ReplayReceiver::Refuse <==> !same && !successor)
}

pub open spec fn observed_receipt_admission_rule(
    stored: &Option<StoredReceipt>, plan: ReceiptAdmission<'_>,
) -> bool {
    match (stored, plan) {
        (None, ReceiptAdmission::Fresh) => true,
        (Some(receipt), ReceiptAdmission::Replay(actual)) => *actual == *receipt,
        _ => false,
    }
}

pub open spec fn ledger_admission_rank_rule(
    admission: ReceiptAdmission<'_>, allocated: i64, rank: i64,
) -> bool {
    rank == match admission {
        ReceiptAdmission::Replay(receipt) => receipt.rank,
        ReceiptAdmission::Fresh => allocated,
    }
}

}
