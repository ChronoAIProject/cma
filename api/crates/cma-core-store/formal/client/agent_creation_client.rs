use cma_core_store::agent_admission::{creation::rules::*, first_command::rules::AdmissionPath};
use vstd::prelude::*;

verus! {

fn a_claim_seals_the_operation_of_its_request<'a>(token: &'a str, operation: &'a str) {
    let sealed = lifecycle_claim(Some(token), Some(operation));
    let unclaimed = lifecycle_claim(None, Some(operation));
    let foreign = lifecycle_claim(Some(token), None);
    assert(sealed == Ok::<Option<(&'a str, &'a str)>, ForeignClaim>(Some((operation, token))) && unclaimed == Ok::<Option<(&'a str, &'a str)>, ForeignClaim>(None) && foreign is Err); // checks agent_creation_claim_rule with agent_creation_client::a_claim_seals_the_operation_of_its_request in agent_creation::only_a_lifecycle_request_brings_a_claim
}

fn only_a_pinned_roster_is_not_judged() {
    let read = judged_credit(AdmissionCredit::Check(Some(7u8)));
    let unread = judged_credit(AdmissionCredit::<u8>::Check(None));
    let pinned = judged_credit(AdmissionCredit::<u8>::PinnedCreate);
    assert(read == Some(Some(7u8)) && unread == Some(None::<u8>) && pinned is None); // checks agent_creation_credit_rule with agent_creation_client::only_a_pinned_roster_is_not_judged in agent_creation::only_a_pinned_roster_is_admitted_without_a_credit_check
}

fn a_refused_gate_stops_a_request() {
    let refused = gate_holds(Some(false));
    let passed = gate_holds(Some(true));
    let unasked = gate_holds(None);
    assert(!refused && passed && unasked); // checks agent_creation_gate_rule with agent_creation_client::a_refused_gate_stops_a_request in agent_creation::a_lost_gate_ends_the_admission
}

fn only_a_plain_message_leaves_the_agent() {
    let plain = keeps_message(AdmissionPath::NonLifecycle);
    let trigger = keeps_message(AdmissionPath::Trigger);
    let onboarding = keeps_message(AdmissionPath::Onboarding);
    let silent = keeps_message(AdmissionPath::NoFirstMessage);
    assert(!plain && trigger && onboarding && silent); // checks agent_creation_message_rule with agent_creation_client::only_a_plain_message_leaves_the_agent in agent_creation::a_first_message_becomes_the_first_command
}

fn a_bound_message_names_its_command() {
    let silent = command_origin(AdmissionPath::NoFirstMessage, false);
    let plain = command_origin(AdmissionPath::NonLifecycle, false);
    let trigger = command_origin(AdmissionPath::Trigger, true);
    let unbound = command_origin(AdmissionPath::Trigger, false);
    let onboarding = command_origin(AdmissionPath::Onboarding, true);
    let unattached = command_origin(AdmissionPath::Onboarding, false);
    assert(silent is Nothing && plain is Reserved && trigger is Named && unbound is Conflict && onboarding is Named && unattached is Unattached); // checks agent_creation_command_rule with agent_creation_client::a_bound_message_names_its_command in agent_creation::a_first_message_becomes_the_first_command
}

}
