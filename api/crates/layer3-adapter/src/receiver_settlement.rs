use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverSettlementFailure {
    Deadline,
    Unavailable,
    IncompatibleProtocol,
    Invalid,
    AuthorityLost,
    Unclassified,
}

impl ReceiverSettlementFailure {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deadline => "deadline",
            Self::Unavailable => "unavailable",
            Self::IncompatibleProtocol => "incompatible_protocol",
            Self::Invalid => "invalid",
            Self::AuthorityLost => "authority_lost",
            Self::Unclassified => "unclassified",
        }
    }

    pub fn is_transient(self) -> bool {
        match self {
            Self::Deadline | Self::Unavailable => true,
            Self::IncompatibleProtocol
            | Self::Invalid
            | Self::AuthorityLost
            | Self::Unclassified => false,
        }
    }
}

pub(crate) fn hyper_failure(error: &hyper::Error) -> ReceiverSettlementFailure {
    use ReceiverSettlementFailure as Failure;
    if error.is_parse() || error.is_user() {
        Failure::Invalid
    } else if error.is_timeout() {
        Failure::Deadline
    } else if error.is_closed() || error.is_incomplete_message() {
        Failure::Unavailable
    } else {
        transport_failure(error)
    }
}

pub(crate) fn transport_failure(
    error: &(dyn std::error::Error + 'static),
) -> ReceiverSettlementFailure {
    use std::io::ErrorKind;
    use ReceiverSettlementFailure as Failure;
    let mut cause = Some(error);
    while let Some(error) = cause {
        if let Some(error) = error.downcast_ref::<std::io::Error>() {
            match error.kind() {
                ErrorKind::TimedOut => return Failure::Deadline,
                ErrorKind::ConnectionRefused
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::NetworkUnreachable
                | ErrorKind::HostUnreachable
                | ErrorKind::BrokenPipe
                | ErrorKind::UnexpectedEof => return Failure::Unavailable,
                _ => (),
            }
        }
        cause = error.source();
    }
    Failure::Unclassified
}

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

pub(crate) fn kube_failure(error: &kube::Error) -> ReceiverSettlementFailure {
    use kube::client::UpgradeConnectionError as Upgrade;
    use ReceiverSettlementFailure as Failure;
    let status = match error {
        kube::Error::Api(response) => response.code,
        kube::Error::UpgradeConnection(Upgrade::ProtocolSwitch(status)) => status.as_u16(),
        kube::Error::HyperError(error)
        | kube::Error::UpgradeConnection(Upgrade::GetPendingUpgrade(error)) => {
            return hyper_failure(error);
        }
        kube::Error::SerdeError(_) | kube::Error::BuildRequest(_) | kube::Error::Auth(_) => {
            return Failure::Invalid;
        }
        kube::Error::UpgradeConnection(_) => return Failure::IncompatibleProtocol,
        _ => return transport_failure(error),
    };
    match status {
        408 | 504 => Failure::Deadline,
        429 | 502 | 503 => Failure::Unavailable,
        400 | 401 | 403 | 405 | 409 | 422 => Failure::Invalid,
        _ => Failure::Unclassified,
    }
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
