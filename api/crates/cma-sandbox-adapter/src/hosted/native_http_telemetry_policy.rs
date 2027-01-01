#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_http_telemetry_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gauge {
    Pools,
    Capacity,
    Reserve,
    Slots,
    CachedConnections,
    Busy,
    Waiting,
}
impl Gauge {
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures native_http_gauge_label_rule(self, label)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Pools => "pools",
            Self::Capacity => "capacity",
            Self::Reserve => "reserve",
            Self::Slots => "slots",
            Self::CachedConnections => "cached_connections",
            Self::Busy => "busy",
            Self::Waiting => "waiting",
        }
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Fresh,
    Reused,
    Retired,
    Cancelled,
}
impl Outcome {
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures native_http_outcome_label_rule(self, label)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Reused => "reused",
            Self::Retired => "retired",
            Self::Cancelled => "cancelled",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(role => ensures native_pool_role_rule(native, role)))]
pub fn pool_metric_role(native: bool) -> &'static str {
    if native { "native" } else { "retained_provider" }
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures native_checkout_outcome_rule(observed, outcome)))]
pub fn checkout_outcome(observed: Option<Outcome>) -> Outcome {
    match observed {
        Some(outcome) => outcome,
        None => Outcome::Cancelled,
    }
}
