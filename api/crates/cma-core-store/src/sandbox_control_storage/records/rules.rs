#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexValue<'a> {
    Text(&'a str),
    Signed(i64),
    Flag(bool),
    Unusable,
}

/// Compare the exact indexed copy, excluding the separately validated embedded record.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures control_index_agrees_rule(key, observed, expected, agrees)))]
pub fn control_index_agrees(key: &str, observed: IndexValue<'_>, expected: IndexValue<'_>) -> bool {
    if key == "record" {
        return true;
    }
    match (observed, expected) {
        (IndexValue::Text(left), IndexValue::Text(right)) => left == right,
        (IndexValue::Signed(left), IndexValue::Signed(right)) => left == right,
        (IndexValue::Flag(left), IndexValue::Flag(right)) => left == right,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlIndexKeys {
    Single(&'static str),
    Pair(&'static str, &'static str),
    Triple(&'static str, &'static str, &'static str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlLedgerIndex {
    pub name: &'static str,
    pub keys: ControlIndexKeys,
    pub direction: i32,
    pub unique: bool,
    pub partial: Option<(&'static str, bool)>,
}

/// Keep the five existing ordered indexes for observation, idempotency, discovery, history and pending custody.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures control_ledger_index_plan_rule(plan)))]
pub fn control_ledger_index_plan() -> [ControlLedgerIndex; 5] {
    [
        ControlLedgerIndex {
            name: "sandbox_control_observations",
            keys: ControlIndexKeys::Triple("queued", "record.admitted_at", "queue_deadline"),
            direction: 1,
            unique: false,
            partial: None,
        },
        ControlLedgerIndex {
            name: "sandbox_control_idempotency",
            keys: ControlIndexKeys::Pair("scope", "key_sha256"),
            direction: 1,
            unique: true,
            partial: None,
        },
        ControlLedgerIndex {
            name: "sandbox_control_discovery",
            keys: ControlIndexKeys::Pair("queued", "_id"),
            direction: 1,
            unique: false,
            partial: None,
        },
        ControlLedgerIndex {
            name: "sandbox_control_applied_history",
            keys: ControlIndexKeys::Pair("sandbox_id", "record.status.at"),
            direction: 1,
            unique: false,
            partial: Some(("queued", false)),
        },
        ControlLedgerIndex {
            name: "sandbox_control_pending",
            keys: ControlIndexKeys::Single("sandbox_id"),
            direction: 1,
            unique: true,
            partial: Some(("queued", true)),
        },
    ]
}
