use super::{OwnershipFailure, OwnershipFailureReason};

pub(crate) struct OwnershipExchangeFailure {
    pub observation: OwnershipFailure,
    pub error: crate::AdapterError,
    settlement_origin: Option<crate::owner_protocol::ReceiverSettlementFailure>,
}

pub(crate) trait WithProviderError {
    fn with_error(self, error: crate::AdapterError) -> OwnershipExchangeFailure;
}

impl WithProviderError for OwnershipFailure {
    fn with_error(self, error: crate::AdapterError) -> OwnershipExchangeFailure {
        OwnershipExchangeFailure {
            observation: self,
            error,
            settlement_origin: None,
        }
    }
}

impl From<OwnershipFailure> for OwnershipExchangeFailure {
    fn from(observation: OwnershipFailure) -> Self {
        observation.with_error(crate::AdapterError::Rejected(
            "runtime ownership negotiation failed or is unsupported".into(),
        ))
    }
}

impl OwnershipExchangeFailure {
    pub(crate) fn with_settlement_origin(
        mut self,
        origin: crate::owner_protocol::ReceiverSettlementFailure,
    ) -> Self {
        self.settlement_origin = Some(origin);
        self
    }

    pub(crate) fn settlement_failure(&self) -> crate::owner_protocol::ReceiverSettlementFailure {
        use crate::owner_protocol::ReceiverSettlementFailure as Failure;
        if let Some(origin) = self.settlement_origin {
            return origin;
        }
        match self.observation.reason {
            OwnershipFailureReason::Deadline => Failure::Deadline,
            OwnershipFailureReason::ProtocolMismatch | OwnershipFailureReason::LeaseMismatch => {
                Failure::IncompatibleProtocol
            }
            OwnershipFailureReason::AuthorityLost => Failure::AuthorityLost,
            OwnershipFailureReason::MalformedReply
            | OwnershipFailureReason::HttpAuthRefused
            | OwnershipFailureReason::HttpRefused
            | OwnershipFailureReason::MissingRoute => Failure::Invalid,
            OwnershipFailureReason::LocalCapacityRefused => Failure::Unavailable,
            OwnershipFailureReason::TransportUnavailable => Failure::Unclassified,
        }
    }
}
