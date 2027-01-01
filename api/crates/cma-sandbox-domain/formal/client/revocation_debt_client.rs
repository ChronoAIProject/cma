use cma_sandbox_domain::credential::{
    append_revocation_debt, credential_generation_successor, SandboxRevokeDebt,
};
use vstd::prelude::*;

verus! {

pub fn check_credential_generation_successor(reserved: u64) {
    let actual = credential_generation_successor(reserved);
    assert(match actual { // checks credential_generation_successor_rule with revocation_debt_client::check_credential_generation_successor in service_access_successor::revocation_debt_and_generation_boundaries
        Some(next) => next as int == reserved as int + 1,
        None => reserved == u64::MAX,
    });
}

pub fn check_revocation_debt_replay(
    debts: &mut Vec<SandboxRevokeDebt>, key: String, time: String,
)
    requires
        old(debts)@.len() == 1,
        old(debts)@[0].provider_key_id@ == key@,
        old(debts)@[0].queued_at@ != time@,
{
    let ghost before = debts@;
    append_revocation_debt(debts, key, time);
    assert(debts@.len() == 1 && debts@[0].queued_at@ == before[0].queued_at@); // checks revocation_debt_append_rule with revocation_debt_client::check_revocation_debt_replay in service_access_successor::revocation_debt_and_generation_boundaries
}

pub fn check_revocation_debt_append(key: String, time: String) {
    let ghost expected_key = key@;
    let ghost expected_time = time@;
    let mut debts = Vec::new();
    append_revocation_debt(&mut debts, key, time);
    assert(debts@.len() == 1);
    assert(debts@[0].provider_key_id@ == expected_key);
    assert(debts@[0].queued_at@ == expected_time);
}

}
