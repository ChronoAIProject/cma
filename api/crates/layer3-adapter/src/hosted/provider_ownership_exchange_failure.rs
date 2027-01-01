use super::{OwnershipFailure, ReceiverRevocationSource};
use crate::owner_protocol::OwnershipPhase;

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

    // formal: core — Pass the typed observation and explicit settlement origin unchanged. | cma_sandbox_contract::owner_protocol::ownership_settlement_class
    pub(crate) fn settlement_failure(&self) -> crate::owner_protocol::ReceiverSettlementFailure {
        cma_sandbox_contract::owner_protocol::ownership_settlement_class(
            self.observation,
            self.settlement_origin,
        )
    }
}

pub(super) struct RevokeOnDrop<'a, T: super::TransportAuthority + ?Sized>(
    pub(super) &'a T,
    pub(super) OwnershipPhase,
);

impl<T: super::TransportAuthority + ?Sized> Drop for RevokeOnDrop<'_, T> {
    fn drop(&mut self) {
        self.0
            .revoke_from(ReceiverRevocationSource::Failure(self.1));
    }
}
