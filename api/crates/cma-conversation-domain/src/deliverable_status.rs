use serde::Serialize;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_status_spec.rs");

/// The observed read status of an answer deliverable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverableStatus {
    Ready,
    Unchecked,
    Changed,
    VersionChanged,
    Missing,
    Denied,
    NotReady,
    TooLarge,
    Unavailable,
}

/// Rule — Return the established Serde index and snake-case name for the observed status.
#[cfg_attr(verus_keep_ghost, verus_spec(wire => ensures deliverable_status_wire_result(status, wire)))]
pub fn deliverable_status_wire(status: DeliverableStatus) -> (u32, &'static str) {
    match status {
        DeliverableStatus::Ready => (0, "ready"),
        DeliverableStatus::Unchecked => (1, "unchecked"),
        DeliverableStatus::Changed => (2, "changed"),
        DeliverableStatus::VersionChanged => (3, "version_changed"),
        DeliverableStatus::Missing => (4, "missing"),
        DeliverableStatus::Denied => (5, "denied"),
        DeliverableStatus::NotReady => (6, "not_ready"),
        DeliverableStatus::TooLarge => (7, "too_large"),
        DeliverableStatus::Unavailable => (8, "unavailable"),
    }
}

impl Serialize for DeliverableStatus {
    // formal: core — Pass the original enum name and checked discriminant and label to Serde. | deliverable_status::deliverable_status_wire
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name) = deliverable_status_wire(*self);
        serializer.serialize_unit_variant("DeliverableStatus", index, name)
    }
}
