verus! {

pub open spec fn native_pool_role_rule(native: bool, role: &str) -> bool {
    role@ == if native { "native"@ } else { "retained_provider"@ }
}

pub open spec fn native_checkout_outcome_rule(observed: Option<Outcome>, outcome: Outcome) -> bool {
    outcome == match observed { Some(value) => value, None => Outcome::Cancelled }
}


pub open spec fn native_http_gauge_label_rule(gauge: Gauge, label: &str) -> bool {
    label@ == match gauge {
        Gauge::Pools => "pools"@,
        Gauge::Capacity => "capacity"@,
        Gauge::Reserve => "reserve"@,
        Gauge::Slots => "slots"@,
        Gauge::CachedConnections => "cached_connections"@,
        Gauge::Busy => "busy"@,
        Gauge::Waiting => "waiting"@,
    }
}

pub open spec fn native_http_outcome_label_rule(outcome: Outcome, label: &str) -> bool {
    label@ == match outcome {
        Outcome::Fresh => "fresh"@,
        Outcome::Reused => "reused"@,
        Outcome::Retired => "retired"@,
        Outcome::Cancelled => "cancelled"@,
    }
}


}
