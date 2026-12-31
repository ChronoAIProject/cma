use cma_sandbox_contract::receiver_settlement::{
    hyper_observation, kube_observation, KubeObservation, ReceiverSettlementFailure,
};

pub(crate) use cma_sandbox_contract::receiver_settlement::transport_failure;

pub(crate) fn hyper_failure(error: &hyper::Error) -> ReceiverSettlementFailure {
    hyper_observation(
        error.is_parse(),
        error.is_user(),
        error.is_timeout(),
        error.is_closed(),
        error.is_incomplete_message(),
    )
    .unwrap_or_else(|| transport_failure(error))
}

pub(crate) fn reqwest_failure(error: &reqwest::Error) -> ReceiverSettlementFailure {
    if let Some(failure) = hyper_observation(false, false, error.is_timeout(), false, false) {
        return failure;
    }
    let mut cause = std::error::Error::source(error);
    while let Some(error) = cause {
        if let Some(error) = error.downcast_ref::<hyper::Error>() {
            return hyper_failure(error);
        }
        cause = error.source();
    }
    transport_failure(error)
}

pub(crate) fn kube_failure(error: &kube::Error) -> ReceiverSettlementFailure {
    use kube::client::UpgradeConnectionError as Upgrade;
    let observation = match error {
        kube::Error::Api(response) => KubeObservation::Status(response.code),
        kube::Error::UpgradeConnection(Upgrade::ProtocolSwitch(status)) => {
            KubeObservation::Status(status.as_u16())
        }
        kube::Error::HyperError(error)
        | kube::Error::UpgradeConnection(Upgrade::GetPendingUpgrade(error)) => {
            return hyper_failure(error);
        }
        kube::Error::SerdeError(_) | kube::Error::BuildRequest(_) | kube::Error::Auth(_) => {
            KubeObservation::InvalidRequest;
        }
        kube::Error::UpgradeConnection(_) => KubeObservation::IncompatibleUpgrade,
        _ => return transport_failure(error),
    };
    kube_observation(observation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ReceiverSettlementFailure as Failure;

    #[test]
    fn kube_dependency_statuses_preserve_terminal_and_unknown_evidence() {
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
            let response = kube::core::Status {
                code: status,
                ..Default::default()
            };
            assert_eq!(
                kube_failure(&kube::Error::Api(Box::new(response))),
                expected
            );
            let upgrade = kube::client::UpgradeConnectionError::ProtocolSwitch(
                http::StatusCode::from_u16(status).unwrap(),
            );
            assert_eq!(
                kube_failure(&kube::Error::UpgradeConnection(upgrade)),
                expected
            );
        }
    }

    #[test]
    fn unreachable_network_and_host_are_transient_but_unclassified_io_is_terminal() {
        use std::io::{Error, ErrorKind};

        for kind in [ErrorKind::NetworkUnreachable, ErrorKind::HostUnreachable] {
            let error = Error::from(kind);
            assert_eq!(transport_failure(&error), Failure::Unavailable);
        }
        assert_eq!(
            transport_failure(&Error::from(ErrorKind::Other)),
            Failure::Unclassified
        );
    }
}
