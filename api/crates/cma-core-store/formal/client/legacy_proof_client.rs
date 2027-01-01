use cma_core_store::agent_log_storage::legacy_proof::rules::*;
use vstd::prelude::*;

verus! {

fn prefix<'a>(head: u64, entries: u64, bytes: usize, history: &'a [u8], head_hash: &'a [u8]) -> (stored: StoredPrefix<'a>)
    ensures stored == (StoredPrefix { head, entries, bytes, through: head, history, head_hash }),
{
    StoredPrefix { head, entries, bytes, through: head, history, head_hash }
}

fn limits() -> (limits: PrefixLimits)
    ensures limits == (PrefixLimits { entries: 8, bytes: 90 }),
{
    PrefixLimits { entries: 8, bytes: 90 }
}

pub fn only_an_empty_log_has_a_zero_digest(hash: &[u8], zero: &[u8])
    requires hash@.len() == 2, hash@[0] == 0, hash@[1] == 7, forall |i: int| 0 <= i < zero@.len() ==> zero@[i] == 0,
{
    let empty = zero_digest(zero);
    let written = zero_digest(hash);
    assert(empty && !written); // checks legacy_zero_digest_rule with legacy_proof_client::only_an_empty_log_has_a_zero_digest in legacy_prefix_admission::an_empty_log_has_the_zero_digest
}

pub fn a_stored_prefix_has_the_history_of_its_agent(own: [u8; 2], own_row: &[u8], foreign: &[u8], hash: &[u8], zero: &[u8])
    requires own_row@ == own@, foreign@ != own@, hash@.len() == 1, hash@[0] == 7,
        forall |i: int| 0 <= i < zero@.len() ==> zero@[i] == 0,
{
    let history = || -> (held: [u8; 2]) ensures held == own { own };
    let agrees = || -> (same: bool) ensures same { true };
    let differs = || -> (same: bool) ensures !same { false };
    let current = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (4, 2), limits(), true, agrees);
    let changed = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (4, 2), limits(), true, differs);
    let unchecked = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (4, 2), limits(), false, differs);
    let stale = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (5, 3), limits(), true, differs);
    let ahead = prefix_admission(prefix(6, 4, 9, own_row, hash), history, 2, (4, 2), limits(), true, agrees);
    let short = prefix_admission(prefix(4, 3, 9, own_row, hash), history, 2, (5, 3), limits(), true, agrees);
    let other = prefix_admission(prefix(4, 4, 9, foreign, hash), history, 2, (4, 2), limits(), true, agrees);
    let empty = prefix_admission(prefix(0, 0, 0, own_row, zero), history, 2, (0, 2), limits(), true, agrees);
    let hashed = prefix_admission(prefix(0, 0, 0, own_row, hash), history, 2, (0, 2), limits(), true, agrees);
    let ghost exact = current is Current && changed is Corrupt && unchecked is Current && stale is Stale
        && ahead is Ahead && short is Corrupt && other is Corrupt && empty is Current && hashed is Corrupt;
    assert(exact); // checks legacy_prefix_admission_rule with legacy_proof_client::a_stored_prefix_has_the_history_of_its_agent in legacy_prefix_admission::a_stored_prefix_is_current_only_for_its_own_agent
}

}
