//! Select the complete set of retained model budget key shapes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("budget_rules_spec.rs");

// rfc3339_at emits UTC whole seconds, without offsets or fractional seconds.
// Match calendar dates (including Gregorian leap years) as well as clock bounds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const RFC3339_UTC_SECONDS: &str = concat!(
    r"(?:[0-9]{4}-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12][0-9]|3[01])|",
    r"(?:0[469]|11)-(?:0[1-9]|[12][0-9]|30)|02-(?:0[1-9]|1[0-9]|2[0-8]))|",
    r"(?:[0-9]{2}(?:0[48]|[2468][048]|[13579][26])|(?:[02468][048]|[13579][26])00)-02-29)",
    r"T(?:[01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z"
);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetCensus {
    pub collection: &'static str,
    pub timeout_seconds: u64,
    pub key_field: &'static str,
    pub utc_seconds: &'static str,
    pub shapes: [BudgetShape; 9],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetSupport {
    Key,
    AgentField(&'static str),
    SignedCounter,
    ScalarStop,
    PlatformTime,
    CloudObservation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetShape {
    pub pattern: &'static str,
    pub support: BudgetSupport,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures archive_budget_census_rule(plan)))]
pub fn budget_census() -> BudgetCensus {
    use BudgetSupport::*;
    BudgetCensus {
        collection: "model_budget_reservations",
        timeout_seconds: 30,
        key_field: "_id",
        utc_seconds: RFC3339_UTC_SECONDS,
        shapes: [
            BudgetShape {
                pattern: "^owner:.+$",
                support: Key,
            },
            BudgetShape {
                pattern: "^command:.+$",
                support: AgentField("record.agent_id"),
            },
            BudgetShape {
                pattern: "^turn:[^:]+:[0-9]+$",
                support: AgentField("record.agent_id"),
            },
            BudgetShape {
                pattern: "^request:[^:]+:.+$",
                support: AgentField("record.hold.scope.agent_id"),
            },
            BudgetShape {
                pattern: "^request-turn:[^:]+:[0-9]+$",
                support: Key,
            },
            BudgetShape {
                pattern: r"\Aplatform-counter:(?:0|[1-9][0-9]{0,18}):(?:[0-9]|1[0-5])\z",
                support: SignedCounter,
            },
            BudgetShape {
                pattern: r"\Astop:[^:]+:[0-9]+\z",
                support: ScalarStop,
            },
            BudgetShape {
                pattern: r"\Aplatform:",
                support: PlatformTime,
            },
            BudgetShape {
                pattern: r"\Aobservation:cloud:",
                support: CloudObservation,
            },
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CounterKey {
    pub key_expression: &'static str,
    pub string_type: &'static str,
    pub separator: &'static str,
    pub seconds_index: i32,
    pub integer_type: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures archive_budget_counter_rule(key)))]
pub fn counter_key() -> CounterKey {
    CounterKey {
        key_expression: "$_id",
        string_type: "string",
        separator: ":",
        seconds_index: 1,
        integer_type: "long",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(known => ensures archive_budget_known_rule(unknown_shape_seen, known)))]
pub fn all_budget_shapes_known(unknown_shape_seen: bool) -> bool {
    !unknown_shape_seen
}
