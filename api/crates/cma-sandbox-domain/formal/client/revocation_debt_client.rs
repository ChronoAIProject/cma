use cma_sandbox_domain::credential::{
    append_revocation_debt, apply_live_credential_delivery, credential_generation_successor,
    SandboxCredentialAuthority, SandboxRevokeDebt,
};
use vstd::prelude::*;

verus! {

pub fn check_credential_generation_successor(reserved: u64) {
    let maximum = credential_generation_successor(u64::MAX - 1);
    let exhausted = credential_generation_successor(u64::MAX);
    assert(maximum == Some(u64::MAX) && exhausted.is_none()); // checks credential_generation_successor_rule with revocation_debt_client::check_credential_generation_successor in service_access_successor::revocation_debt_and_generation_boundaries
    let actual = credential_generation_successor(reserved);
    assert((actual is None) == (reserved == u64::MAX));
    if let Some(next) = actual {
        assert(next as int == reserved as int + 1);
    }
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

pub fn check_live_credential_publication(
    current: &mut Option<SandboxCredentialAuthority>,
    pending: &mut Option<SandboxCredentialAuthority>,
    at: String,
) {
    let ghost expected = *pending;
    let ghost expected_time = at@;
    let mut debts = Vec::new();
    let mut updated = String::new();
    let mut revision = u64::MAX - 1;
    let applied = apply_live_credential_delivery(
        current, pending, &mut debts, &mut updated, &mut revision, "prior".to_owned(), at,
    );
    assert(revision == u64::MAX); // checks live_credential_publication_rule with revocation_debt_client::check_live_credential_publication in service_access_successor::live_credential_publication_preserves_candidate_boundaries
    assert(applied && *current == expected && *pending is None && updated@ == expected_time);
    assert(debts@.len() == 1 && debts@[0].provider_key_id@ == "prior"@ && debts@[0].queued_at@ == expected_time);

    let ghost installed = *current;
    let ghost recorded_debt = debts@;
    let refused = apply_live_credential_delivery(
        current, pending, &mut debts, &mut updated, &mut revision, "other".to_owned(), "different".to_owned(),
    );
    assert(!refused && *current == installed && *pending is None);
    assert(revision == u64::MAX && debts@ == recorded_debt && updated@ == expected_time);
}

}
