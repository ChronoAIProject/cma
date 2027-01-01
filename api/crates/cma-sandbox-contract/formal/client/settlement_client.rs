use cma_sandbox_contract::receiver_settlement::{
    hyper_observation, io_failure, kube_observation, kube_status_failure, reqwest_observation, terminal_evidence, IoObservation, KubeObservation,
    ReceiverSettlementFailure as Failure,
};
use vstd::prelude::*;

verus! {

pub fn check_settlement_io() {
    let timeout = io_failure(IoObservation::Timeout);
    let host = io_failure(IoObservation::HostUnreachable);
    let bad = io_failure(IoObservation::Other);
    assert(timeout == Some(Failure::Deadline) && host == Some(Failure::Unavailable) && bad.is_none()); // checks settlement_io_rule with settlement_client::check_settlement_io in receiver_settlement::first_classified_transport_observation_keeps_its_category
}

pub fn check_reqwest_timeout(timed_out: bool) {
    let observed = reqwest_observation(timed_out);
    assert(observed == if timed_out { Some(Failure::Deadline) } else { None }); // checks reqwest_timeout_rule with settlement_client::check_reqwest_timeout in receiver_settlement::reqwest_timeout_precedes_source_chain
}

pub fn check_settlement_hyper() {
    let invalid = hyper_observation(true, false, true, true, false);
    let timeout = hyper_observation(false, false, true, true, true);
    let closed = hyper_observation(false, false, false, false, true);
    let empty = hyper_observation(false, false, false, false, false);
    assert(invalid == Some(Failure::Invalid) && timeout == Some(Failure::Deadline) && closed == Some(Failure::Unavailable) && empty.is_none()); // checks settlement_hyper_rule with settlement_client::check_settlement_hyper in receiver_settlement::first_classified_transport_observation_keeps_its_category
}

pub fn check_settlement_status() {
    let missing = kube_status_failure(404);
    let invalid = kube_status_failure(403);
    let transient = kube_status_failure(503);
    let gateway = kube_status_failure(504);
    assert(missing is Unclassified && invalid is Invalid && transient is Unavailable && gateway is Deadline); // checks settlement_status_rule with settlement_client::check_settlement_status in receiver_settlement::dependency_http_statuses_keep_the_original_exact_categories
}

pub fn check_settlement_terminal() {
    let transient = terminal_evidence(Failure::Deadline);
    let terminal = terminal_evidence(Failure::AuthorityLost);
    assert(transient.is_none() && terminal == Some(Failure::AuthorityLost)); // checks settlement_terminal_rule with settlement_client::check_settlement_terminal in receiver_settlement::terminal_watch_keeps_the_first_nontransient_failure
}


pub fn check_kube_observations() {
    let request = kube_observation(KubeObservation::InvalidRequest);
    let upgrade = kube_observation(KubeObservation::IncompatibleUpgrade);
    let response = kube_observation(KubeObservation::Status(429));
    assert(request is Invalid && upgrade is IncompatibleProtocol && response is Unavailable); // checks settlement_kube_rule with settlement_client::check_kube_observations in receiver_settlement::dependency_http_statuses_keep_the_original_exact_categories
}

}
