use std::sync::{Arc, OnceLock};

pub use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure;
pub(crate) use cma_sandbox_adapter::native_http_observation::{
    hyper_failure, kube_failure, transport_failure,
};

pub(crate) fn reqwest_failure(error: &reqwest::Error) -> ReceiverSettlementFailure {
    use ReceiverSettlementFailure as Failure;
    if error.is_timeout() {
        return Failure::Deadline;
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

/// A terminal validation result survives cancellation and diagnostic awaits.
/// Transient observations are never retained here or reused by a later attempt.
#[derive(Clone, Default)]
pub struct ReceiverSettlementWatch(Arc<OnceLock<ReceiverSettlementFailure>>);

impl ReceiverSettlementWatch {
    pub fn record(&self, failure: ReceiverSettlementFailure) {
        if !failure.is_transient() {
            let _ = self.0.set(failure);
        }
    }

    pub fn terminal(&self) -> Option<ReceiverSettlementFailure> {
        self.0.get().copied()
    }
}
