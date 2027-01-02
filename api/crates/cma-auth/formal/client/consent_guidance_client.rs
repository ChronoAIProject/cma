use cma_auth::{
    consent_guidance::*,
    person_access::{AfterFetch, Operation},
};
use vstd::prelude::*;

verus! {

pub fn check_refusal_step() {
    let guidance = refusal_step(true, None);
    let base = refusal_step(true, Some(0));
    let named = refusal_step(true, Some(1));
    assert(base is Base && named is Named);
    assert(guidance is ReadNames); // checks refusal_step_rule with consent_guidance_client::check_refusal_step in consent_guidance::pending_guidance_consumes_one_read
}

pub fn check_consent_destination() {
    let upper = consent_destination(None, LinkRequest::Parse { bytes: 2049 });
    assert(upper is Discard);
    let target = Destination { control: false, whitespace: false, https: true, host: true, username: false, password: false };
    let names = Names { count: 40, blank: false, control: false };
    let replace = consent_destination(Some(target), LinkRequest::Named { names });
    let extra = consent_destination(Some(target), LinkRequest::Stored {
        current: true, missing: true, names, increasing: true, path: true, fragment: false, ordered: true, apps: 1, pairs: 42,
    });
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
