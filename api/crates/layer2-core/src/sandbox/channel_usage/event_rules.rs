//! Derive the retained event metadata from the original channel change.

use super::{ChannelBindingChangeReason, ChannelBindingReference, ChannelUsageChange};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_rules_spec.rs");

impl ChannelUsageChange {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures introduced_channel_binding_rule(self, result)))]
    pub fn introduced_binding(&self) -> Option<&ChannelBindingReference> {
        match self {
            Self::Attach { binding } | Self::Replace { binding, .. } => Some(binding),
            _ => None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_detached_time_rule(change, at, result)))]
pub fn channel_detached_time<'a>(change: &ChannelUsageChange, at: &'a str) -> Option<&'a str> {
    match change {
        ChannelUsageChange::Detach { .. } | ChannelUsageChange::Replace { .. } => Some(at),
        ChannelUsageChange::Attach { .. } | ChannelUsageChange::Use { .. } => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_next_revision_rule(revision, result)))]
pub fn channel_next_revision(revision: u64) -> Option<u64> {
    if revision < i64::MAX as u64 {
        Some(revision + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_change_reason_rule(change, reason, result)))]
pub fn channel_change_reason(
    change: &ChannelUsageChange,
    reason: ChannelBindingChangeReason,
) -> bool {
    use ChannelBindingChangeReason as Reason;
    match change {
        ChannelUsageChange::Attach { .. } => {
            matches!(
                reason,
                Reason::Attachment | Reason::AdministrativeIntervention
            )
        }
        ChannelUsageChange::Replace {
            before_binding_id,
            binding,
        } => {
            matches!(
                reason,
                Reason::Reset | Reason::Rebind | Reason::AdministrativeIntervention
            ) && match &binding.previous_binding_id {
                Some(previous) => previous.as_str() == before_binding_id.as_str(),
                None => false,
            }
        }
        ChannelUsageChange::Use { .. } => matches!(reason, Reason::AcceptedCommand),
        ChannelUsageChange::Detach { .. } => {
            matches!(
                reason,
                Reason::Detachment
                    | Reason::Reset
                    | Reason::Rebind
                    | Reason::AdministrativeIntervention
            )
        }
    }
}
