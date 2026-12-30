#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_settlement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_label(self, result)))]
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

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transient_failure(self, result)))]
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
