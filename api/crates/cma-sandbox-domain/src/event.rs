//! Resource-neutral durable event envelope.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_types::{nonblank, rfc3339_at, CoreError};

#[cfg(verus_keep_ghost)]
include!("event_spec.rs");

pub use crate::event_kinds::{EventKind, PressureDimension};

/// One ordered event owned by an opaque resource identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Event {
    pub resource_id: String,
    pub sequence: u64,
    pub at: String,
    pub kind: EventKind,
}

impl Event {
    // formal: blocked — SystemTime::now supplies the instant after check_event_identity, then dated_event preserves the rendered value and original inputs. | check_event_identity_rule, dated_event_rule
    pub fn new(
        resource_id: impl Into<String>,
        sequence: u64,
        kind: EventKind,
    ) -> Result<Self, CoreError> {
        let resource_id = resource_id.into();
        check_event_identity(&resource_id, sequence)?;
        Ok(dated_event(
            resource_id,
            sequence,
            rfc3339_at(std::time::SystemTime::now()),
            kind,
        ))
    }
}

/// Refuse any all-whitespace resource identifier or zero sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures check_event_identity_rule(resource_id, sequence, result)))]
pub fn check_event_identity(resource_id: &str, sequence: u64) -> Result<(), CoreError> {
    if nonblank(resource_id) && sequence != 0 {
        Ok(())
    } else {
        Err(CoreError::InvalidRequest(
            "an event requires a resource id and positive sequence".to_owned(),
        ))
    }
}

/// Use the original event data and the supplied wall-clock rendering.
#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures dated_event_rule(resource_id, sequence, at, kind, event)))]
pub fn dated_event(resource_id: String, sequence: u64, at: String, kind: EventKind) -> Event {
    Event {
        resource_id,
        sequence,
        at,
        kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_round_trips_an_event() {
        let event = Event::new("resource-a", 1, EventKind::Created).unwrap();
        let encoded = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&encoded).unwrap(), event);
        assert!(Event::new("", 1, EventKind::Deleted).is_err());
        assert!(Event::new("resource-a", 0, EventKind::Deleted).is_err());
    }
}
