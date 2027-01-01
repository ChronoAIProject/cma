verus! {

/// A delivery clears the hold even on a claimed event. Otherwise both billing
/// and an outstanding claim must be absent for erasure to proceed. A delivery
/// field that holds no boolean proves no delivery and is named as damaged.
pub open spec fn erasure_usage_hold_rule<B>(
    delivered: Option<Option<bool>>, billing_enabled: bool, has_claim: bool,
    unsettled: B, damaged: B, hold: Option<B>,
) -> bool {
    if delivered == Some(Some(true)) || (!billing_enabled && !has_claim) {
        hold is None
    } else if delivered is Some && delivered->0 is None {
        hold == Some(damaged)
    } else {
        hold == Some(unsettled)
    }
}

/// Disabled billing permits unclaimed events to be selected with delivered ones.
pub open spec fn erasure_usage_delete_policy_rule(
    billing_enabled: bool, policy: UsageDeletePolicy,
) -> bool {
    match policy {
        UsageDeletePolicy::Delivered => billing_enabled,
        UsageDeletePolicy::DeliveredOrUnclaimed => !billing_enabled,
    }
}

}
