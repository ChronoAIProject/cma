use cma_core_store::agent_log_segments::active_proof::stored_rules::active_certificate_carry_rule;
use cma_core_store::agent_log_segments::active_proof::stored_rules::active_certificate_carry_answers_once;
use cma_core_store::agent_log_segments::active_proof::stored_rules::{
    certificate_carry, readiness, required_grant, CertificateCarry, ClaimSide, Readiness,
};
use vstd::prelude::*;

verus! {

struct Record {
    value: u64,
}

fn same_record(left: &Record, right: &Record) -> (same: bool)
    ensures same == (left.value == right.value),
{
    left.value == right.value
}

pub fn only_an_unchanged_conversation_carries_its_certificate() {
    let same = Record { value: 7 };
    let other = Record { value: 8 };
    let carried = certificate_carry(true, ClaimSide { conversation: &same, revision: 3 }, ClaimSide { conversation: &same, revision: 4 }, same_record);
    let changed = certificate_carry(true, ClaimSide { conversation: &same, revision: 3 }, ClaimSide { conversation: &other, revision: 4 }, same_record);
    let disabled = certificate_carry(false, ClaimSide { conversation: &same, revision: 3 }, ClaimSide { conversation: &same, revision: 4 }, same_record);
    let ghost exact = carried == Some(CertificateCarry { read_revision: 3, write_revision: 4 })
        && changed is None && disabled is None;
    assert(exact); // checks active_certificate_carry_rule with active_certificate_stored_client::only_an_unchanged_conversation_carries_its_certificate in active_certificate_prepare::stored_certificates_keep_the_original_claim_and_readiness_choices
}

pub fn an_enabled_reader_requires_an_inspected_complete_schema() {
    let off = readiness(false, None);
    let first = readiness(true, None);
    let complete = readiness(true, Some(0));
    let missing = readiness(true, Some(1));
    assert(off is Ready && first is Inspect && complete is Ready && missing is Migrate); // checks active_certificate_readiness_rule with active_certificate_stored_client::an_enabled_reader_requires_an_inspected_complete_schema in active_certificate_prepare::stored_certificates_keep_the_original_claim_and_readiness_choices
}

pub fn the_required_grant_names_every_original_action(database: &str) {
    let grant = required_grant(database);
    let ghost exact = grant.database@ == database@ && grant.collection@ == "agent_log_active_proofs_v1"@
        && grant.actions@.len() == 5 && grant.actions@[0]@ == "find"@ && grant.actions@[1]@ == "insert"@
        && grant.actions@[2]@ == "update"@ && grant.actions@[3]@ == "remove"@ && grant.actions@[4]@ == "listIndexes"@;
    assert(exact); // checks active_certificate_grant_rule with active_certificate_stored_client::the_required_grant_names_every_original_action in active_certificate_prepare::stored_certificates_keep_the_original_claim_and_readiness_choices
}

proof fn certificate_carry_returns_one_answer<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    enabled: bool,
    current: ClaimSide<'a, C>,
    claimed: ClaimSide<'a, C>,
    equal: F,
    answer: Option<CertificateCarry>,
    alternative: Option<CertificateCarry>,
)
    requires
        active_certificate_carry_answers_once(enabled, current, claimed, equal),
        active_certificate_carry_rule(enabled, current, claimed, equal, answer),
        active_certificate_carry_rule(enabled, current, claimed, equal, alternative),
    ensures
        answer == alternative,
{
}

}
