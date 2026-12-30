//! Decide effect windows, audit retention, and failed enqueue rollback.
use super::{sampled_identity, sampling_applies};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_admission_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditRetention {
    Always,
    SampledIn,
    SampledOut,
}

// Rule — Only identified GET or HEAD reads of the two operational resources may be sampled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_eligibility_rule(enabled, method, status, identified, read, route, result)))]
pub fn audit_eligible(
    enabled: bool,
    method: &str,
    status: u16,
    identified: bool,
    read: bool,
    route: Option<&str>,
) -> bool {
    let read_method = method == "GET" || method == "HEAD";
    let operational = match route {
        Some(route) => route == "/api/v1/sandboxes/{id}" || route == "/api/v1/workspaces/{id}",
        None => false,
    };
    sampling_applies(enabled, read_method, status, identified, read, operational)
}

// Rule — Eligible reads with unparseable IDs are retained without sampling; otherwise retain exactly the one-in-sixteen sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_retention_rule(identity, result)))]
pub fn audit_retention(identity: Option<u128>) -> AuditRetention {
    match identity {
        None => AuditRetention::Always,
        Some(id) if sampled_identity(id) => AuditRetention::SampledIn,
        Some(_) => AuditRetention::SampledOut,
    }
}

// Rule — A bounded effect can reserve only a positive observed duration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_effect_duration_rule(remaining_nanos, result)))]
pub fn effect_duration_allowed(remaining_nanos: Option<u128>) -> bool {
    match remaining_nanos {
        Some(remaining) => remaining > 0,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QueueReservations {
    None,
    RecordOnly,
    Both,
}

// Rule — A failed byte reservation releases the record slot already acquired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_reservation_plan_rule(record, bytes, result)))]
pub fn queue_reservation_plan(record: bool, bytes: bool) -> QueueReservations {
    if !record {
        QueueReservations::None
    } else if !bytes {
        QueueReservations::RecordOnly
    } else {
        QueueReservations::Both
    }
}

// Rule — Only string text in an output_text part of a message is selected, including empty strings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_fragment_rule(item, part, text, result)))]
pub fn public_response_fragment<'a>(
    item: Option<&str>,
    part: Option<&str>,
    text: Option<&'a str>,
) -> Option<&'a str> {
    if crate::response_rules::matches_text(item, "message")
        && crate::response_rules::matches_text(part, "output_text")
    {
        text
    } else {
        None
    }
}

// Rule — Render every selected fragment in order, with two newlines between adjacent fragments.
#[cfg_attr(verus_keep_ghost, verus_spec(rendered => ensures response_join_rule(fragments@, rendered)))]
pub fn join_response_fragments(fragments: &[&str]) -> String {
    let mut index = 0;
    let mut joined = String::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fragments.len(),
            joined@ == joined_fragment_prefix(fragments@, index as nat),
        decreases fragments.len() - index
    ))]
    while index < fragments.len() {
        if index != 0 {
            joined.push_str("\n\n");
        }
        joined.push_str(fragments[index]);
        index += 1;
        proof! {
            reveal_with_fuel(joined_fragment_prefix, 2);
            assert(joined@ == joined_fragment_prefix(fragments@, index as nat));
        }
    }
    joined
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QueueInitialization {
    pub accepting: bool,
    pub records: usize,
    pub bytes: usize,
    pub record_limit: usize,
    pub byte_limit: usize,
}

// Rule — A fresh activity queue accepts records, starts empty and retains both configured budgets.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_initialization_rule(record_limit, byte_limit, result)))]
pub fn queue_initialization(record_limit: usize, byte_limit: usize) -> QueueInitialization {
    QueueInitialization {
        accepting: true,
        records: 0,
        bytes: 0,
        record_limit,
        byte_limit,
    }
}
