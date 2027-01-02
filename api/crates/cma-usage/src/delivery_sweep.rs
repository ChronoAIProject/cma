//! Bound the number of delivery attempts started on a visit and the time spent starting work.

use crate::opening_delivery::EventDisposition;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delivery_sweep_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EVENTS_PER_VISIT: u32 = 32;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TICK_BUDGET_MS: u128 = 4_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryStep {
    NextEvent,
    NextStream,
    EndTick,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryPage {
    Waiting,
    Inventory,
}

// Rule — Prefer waiting heads, with an inventory turn after a tick that could not reach it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_pages_rule(inventory_due, result)))]
pub fn delivery_pages(inventory_due: bool) -> (DeliveryPage, DeliveryPage) {
    if inventory_due {
        (DeliveryPage::Inventory, DeliveryPage::Waiting)
    } else {
        (DeliveryPage::Waiting, DeliveryPage::Inventory)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryMember {
    Missing,
    Allocated { id: String, namespace: String },
    Measured {
        schema: Option<i64>,
        canonical_stream: bool,
        canonical_source: bool,
        key: String,
        expected_key: String,
        stream: String,
        source: String,
        metadata_id: String,
        metadata_source: String,
        namespace: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisitAdmission {
    ReadMember,
    Visit,
    Skip,
    EndTick,
}

// Rule — Visit an exact active stream only once, within the tick budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delivery_visit_rule(elapsed_ms, already_visited, stream, namespace, member, result)
))]
pub fn delivery_visit(
    elapsed_ms: u128,
    already_visited: bool,
    stream: &str,
    namespace: &str,
    member: Option<&DeliveryMember>,
) -> VisitAdmission {
    if elapsed_ms >= TICK_BUDGET_MS {
        return VisitAdmission::EndTick;
    }
    if already_visited {
        return VisitAdmission::Skip;
    }
    let active = match member {
        None => return VisitAdmission::ReadMember,
        Some(DeliveryMember::Missing) => return VisitAdmission::Skip,
        Some(DeliveryMember::Allocated { id, namespace: stored }) =>
            id.as_str() == stream && stored.as_str() == namespace,
        Some(DeliveryMember::Measured {
            schema, canonical_stream, canonical_source, key, expected_key, stream: id, source,
            metadata_id, metadata_source, namespace: stored,
        }) => *schema == Some(1) && *canonical_stream && *canonical_source
            && key.as_str() == expected_key.as_str()
            && id.as_str() == stream && metadata_id.as_str() == stream
            && metadata_source.as_str() == source.as_str() && stored.as_str() == namespace,
    };
    if active { VisitAdmission::Visit } else { VisitAdmission::Skip }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryRead<T> {
    Pending(T),
    Audit,
    Skip,
}

// Rule — Use the oldest pending row, or audit only on the first inventory visit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delivery_head_rule(page, visited, pending, result)
))]
pub fn delivery_head<T>(page: DeliveryPage, visited: u32, pending: Option<T>) -> DeliveryRead<T> {
    match pending {
        Some(row) => DeliveryRead::Pending(row),
        None if matches!(page, DeliveryPage::Inventory) && visited == 0 => DeliveryRead::Audit,
        None => DeliveryRead::Skip,
    }
}

// Rule — Only a newly recorded receipt can advance a stream within its visit and tick budgets.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    delivery_step_rule(elapsed_ms, visited, limit, disposition, audit, recorded, step)
))]
pub fn delivery_step<R>(
    elapsed_ms: u128,
    visited: u32,
    limit: u32,
    disposition: Option<&EventDisposition<R>>,
    audit: bool,
    recorded: bool,
) -> DeliveryStep {
    if elapsed_ms >= TICK_BUDGET_MS
        || matches!(disposition, Some(EventDisposition::ProducerForbidden))
    {
        return DeliveryStep::EndTick;
    }
    if visited < limit && visited < EVENTS_PER_VISIT && !audit && recorded
        && matches!(disposition, Some(EventDisposition::Accepted(_)))
    {
        DeliveryStep::NextEvent
    } else {
        DeliveryStep::NextStream
    }
}
