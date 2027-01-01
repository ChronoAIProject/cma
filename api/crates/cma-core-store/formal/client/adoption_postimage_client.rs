use cma_core_store::agent_worker_transaction::adoption_witness::rules::{
    canonical_effect, published_state, server_lease, LeaseUse, State,
};
use vstd::prelude::*;

verus! {

fn a_server_check_names_the_exact_signed_fence() {
    let publish = server_lease(7, LeaseUse::Publish);
    let retire = server_lease(i64::MAX as u64, LeaseUse::Retire);
    let too_large = server_lease(i64::MAX as u64 + 1, LeaseUse::Publish);
    let ghost checks_both_uses_and_the_signed_limit = (publish matches Some(plan) && plan.fence == 7 && plan.purpose is Publish)
        && (retire matches Some(retire_plan) && retire_plan.fence == i64::MAX && retire_plan.purpose is Retire)
        && too_large is None;
    assert(checks_both_uses_and_the_signed_limit); // checks adoption_server_lease_rule with adoption_postimage_client::a_server_check_names_the_exact_signed_fence in adoption_witness::the_server_checks_the_same_live_lease
}

fn only_the_volatile_effect_fields_are_neutral() {
    let fields = canonical_effect::<u8>();
    assert(fields.lease is None && fields.fence == 0 && fields.revision == 0 && fields.updated_at@.len() == 0); // checks adoption_effect_fields_rule with adoption_postimage_client::only_the_volatile_effect_fields_are_neutral in adoption_witness::a_retired_witness_allows_only_the_same_effect
}

fn only_an_admitted_witness_can_be_published() {
    let admitted = published_state(State::Admitted);
    let published = published_state(State::Published);
    let retired = published_state(State::Retired);
    assert(admitted == Some(State::Published) && published is None && retired is None); // checks adoption_published_state_rule with adoption_postimage_client::only_an_admitted_witness_can_be_published in adoption_prepared::a_publication_holds_its_witness_and_marks_it
}

}
