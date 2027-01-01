use crate::{error::AdapterError, receiver_settlement::ReceiverSettlementFailure};

use super::{ownership_settlement_class, OwnershipFailure};

/// The original diagnostic observation and provider error for one exchange.
pub struct OwnershipExchangeFailure {
    pub observation: OwnershipFailure,
    pub error: AdapterError,
    settlement_origin: Option<ReceiverSettlementFailure>,
}

impl OwnershipFailure {
    // formal: no decision — Store the original observation and error without settlement evidence.
    pub fn with_error(self, error: AdapterError) -> OwnershipExchangeFailure {
        OwnershipExchangeFailure {
            observation: self,
            error,
            settlement_origin: None,
        }
    }
}

impl From<OwnershipFailure> for OwnershipExchangeFailure {
    // formal: no decision — Pair the original observation with the fixed fallback diagnostic.
    fn from(observation: OwnershipFailure) -> Self {
        observation.with_error(AdapterError::Rejected(
            "runtime ownership negotiation failed or is unsupported".into(),
        ))
    }
}

impl OwnershipExchangeFailure {
    // formal: no decision — Retain the supplied settlement origin and preserve the original exchange.
    pub fn with_settlement_origin(mut self, origin: ReceiverSettlementFailure) -> Self {
        self.settlement_origin = Some(origin);
        self
    }

    // formal: core — Pass the typed observation and explicit settlement origin unchanged. | owner_protocol::failure::ownership_settlement_class
    pub fn settlement_failure(&self) -> ReceiverSettlementFailure {
        ownership_settlement_class(self.observation, self.settlement_origin)
    }
}
