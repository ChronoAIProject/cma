use cma_auth::{
    consent_guidance::*,
    person_access::{AfterFetch, Operation},
};
use std::cmp::Ordering::*;
use vstd::prelude::*;

verus! {

pub fn check_refusal_step() {
    let guidance = refusal_step(true, None);
    let base = refusal_step(true, Some(0));
    let named = refusal_step(true, Some(1));
    assert(base is Base && named is Named);
    assert(guidance is ReadNames); // checks refusal_step_rule with consent_guidance_client::check_refusal_step in consent_guidance::pending_guidance_consumes_one_read
}

pub fn check_stored_name_order() {
    let empty = stored_name_order(&[]);
    let sorted = stored_name_order(&[Less, Less]);
    let reversed = stored_name_order(&[Greater, Less]);
    let tied = stored_name_order(&[Less, Equal]);
    assert(empty && sorted && !reversed);
    assert(!tied); // checks stored_name_order_rule with consent_guidance_client::check_stored_name_order in consent_guidance::stored_names_must_increase_at_every_pair
}

pub fn check_consent_destination() {
    let inactive = consent_destination(None, LinkRequest::Receipt { current: true, missing: false });
    let current = consent_destination(None, LinkRequest::Receipt { current: true, missing: true });
    let names = Names { count: 40, blank: false, control: false };
    let ordered = consent_destination(None, LinkRequest::Services { names, increasing: true });
    let unordered = consent_destination(None, LinkRequest::Services { names, increasing: false });
    assert(inactive is Discard && current is ReadNames && ordered is ReadLink && unordered is Discard);
    let upper = consent_destination(None, LinkRequest::Length { bytes: 2049, stored_names: None });
    let many = consent_destination(None, LinkRequest::Length { bytes: 1, stored_names: Some(41) });
    let limit = consent_destination(None, LinkRequest::Length { bytes: 2048, stored_names: Some(40) });
    assert(upper is Discard && many is NamesOnly && limit is CheckText);
    let provider = consent_destination(None, LinkRequest::Text { stored: false, control: false, whitespace: true });
    let stored = consent_destination(None, LinkRequest::Text { stored: true, control: false, whitespace: true });
    let control = consent_destination(None, LinkRequest::Text { stored: true, control: true, whitespace: true });
    assert(provider is Discard && stored is Parse && control is NamesOnly);
    let target = Destination { https: true, host: true, username: false, password: false };
    let replace = consent_destination(Some(target), LinkRequest::Named { names });
    let receipt = ["a".to_owned(), "b".to_owned()];
    let query = ["a".to_owned(), "b".to_owned()];
    let reversed = ["b".to_owned(), "a".to_owned()];
    let accepted = consent_destination(Some(target), LinkRequest::Stored {
        names: &receipt, services: &query, path: true, fragment: false, apps: 1, pairs: 3,
    });
    let swapped = consent_destination(Some(target), LinkRequest::Stored {
        names: &receipt, services: &reversed, path: true, fragment: false, apps: 1, pairs: 3,
    });
    let extra = consent_destination(Some(target), LinkRequest::Stored {
        names: &receipt, services: &query, path: true, fragment: false, apps: 1, pairs: 4,
    });
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert forall |i: int| 0 <= i < 2 implies (#[trigger] receipt@[i])@ == query@[i]@ by {
            assert(i == 0 || i == 1);
        }
        assert(receipt@[0]@ != reversed@[0]@);
    }
    assert(accepted is Use);
    assert(swapped is NamesOnly);
    assert(replace is ReplaceServices);
    assert(extra is NamesOnly); // checks consent_destination_rule with consent_guidance_client::check_consent_destination in consent_guidance::links_are_bounded_and_stored_links_must_match_the_receipt
}

pub fn check_consent_parameter() {
    let service = consent_parameter("service", "");
    let empty = consent_parameter("app", "");
    proof { reveal_strlit(""); reveal_strlit("app"); reveal_strlit("service"); }
    assert(service is Service);
    assert(empty is Other); // checks consent_parameter_rule with consent_guidance_client::check_consent_parameter in consent_guidance::only_exact_service_and_nonempty_app_parameters_count
}

pub fn check_consent_instructions() {
    let reason = Guidance::Initial { operation: Operation::Message, action: AfterFetch::NeedPerson };
    let initial = consent_instructions(reason, true, true);
    let manual = consent_instructions(Guidance::Restricted, false, true);
    assert(manual.action is TickManually && manual.list_names);
    assert(initial.action is AgreeAndSend && !initial.list_names); // checks consent_instructions_rule with consent_guidance_client::check_consent_instructions in consent_guidance::a_person_performs_the_original_work_once
}

}
