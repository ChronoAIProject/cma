use cma_sandbox_contract::receiver_settlement::{
    hyper_observation, io_failure, kube_observation, kube_status_failure, reqwest_observation, IoObservation,
    KubeObservation, ReceiverSettlementFailure as Failure, ReceiverSettlementWatch,
};

#[test]
fn first_classified_transport_observation_keeps_its_category() {
    assert_eq!(io_failure(IoObservation::Timeout), Some(Failure::Deadline));
    assert_eq!(
        io_failure(IoObservation::HostUnreachable),
        Some(Failure::Unavailable)
    );
    assert_eq!(io_failure(IoObservation::Other), None);
    assert_eq!(
        hyper_observation(true, false, true, false, true),
        Some(Failure::Invalid)
    );
    assert_eq!(
        hyper_observation(false, false, true, true, true),
        Some(Failure::Deadline)
    );
    assert_eq!(
        hyper_observation(false, false, false, false, true),
        Some(Failure::Unavailable)
    );
    assert_eq!(hyper_observation(false, false, false, false, false), None);
}

#[test]
fn dependency_http_statuses_keep_the_original_exact_categories() {
    for (status, expected) in [
        (403, Failure::Invalid),
        (404, Failure::Unclassified),
        (429, Failure::Unavailable),
        (500, Failure::Unclassified),
        (501, Failure::Unclassified),
        (502, Failure::Unavailable),
        (503, Failure::Unavailable),
        (504, Failure::Deadline),
        (505, Failure::Unclassified),
        (599, Failure::Unclassified),
    ] {
        assert_eq!(kube_status_failure(status), expected);
        assert_eq!(kube_observation(KubeObservation::Status(status)), expected);
    }
    assert_eq!(
        kube_observation(KubeObservation::InvalidRequest),
        Failure::Invalid
    );
    assert_eq!(
        kube_observation(KubeObservation::IncompatibleUpgrade),
        Failure::IncompatibleProtocol
    );
}

#[test]
fn terminal_watch_keeps_the_first_nontransient_failure() {
    let watch = ReceiverSettlementWatch::default();
    let retained = watch.clone();
    watch.record(Failure::Deadline);
    watch.record(Failure::Unavailable);
    assert_eq!(watch.terminal(), None);
    retained.record(Failure::AuthorityLost);
    watch.record(Failure::Invalid);
    assert_eq!(watch.terminal(), Some(Failure::AuthorityLost));
    assert_eq!(retained.terminal(), Some(Failure::AuthorityLost));
}

#[test]
fn reqwest_timeout_precedes_source_chain() {
    assert_eq!(reqwest_observation(true), Some(Failure::Deadline));
    assert_eq!(reqwest_observation(false), None);
}
