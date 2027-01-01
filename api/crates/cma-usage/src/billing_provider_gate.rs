//! Validate retained billing coordinates before making any provider call.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_provider_gate_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchPlan {
    TargetChanged,
    OwnerMismatch,
    NoEvents,
    VerifyProvider,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    billing_batch_plan_rule(version, retained_url, config_url, retained_owner, event_owner, events, plan)
))]
pub fn billing_batch_plan(
    version: u8,
    retained_url: &str,
    config_url: &str,
    retained_owner: &str,
    event_owner: &str,
    events: usize,
) -> BatchPlan {
    if version != 1 || retained_url != config_url {
        BatchPlan::TargetChanged
    } else if retained_owner != event_owner {
        BatchPlan::OwnerMismatch
    } else if events == 0 {
        BatchPlan::NoEvents
    } else {
        BatchPlan::VerifyProvider
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Subscription<'a> {
    pub id: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub plan: Option<&'a str>,
    pub status: Option<&'a str>,
    pub timing: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    billing_subscription_rule(observed, id, owner, plan, valid)
))]
pub fn billing_subscription(
    observed: &Subscription<'_>,
    id: &str,
    owner: &str,
    plan: &str,
) -> bool {
    observed.id == Some(id) && observed.owner == Some(owner) && observed.plan == Some(plan)
        && observed.status == Some("active") && observed.timing == Some("calendar")
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    billing_customer_rule(id, timezone, owner, valid)
))]
pub fn billing_customer(id: Option<&str>, timezone: Option<&str>, owner: &str) -> bool {
    id == Some(owner) && (timezone == Some("UTC") || timezone == Some("Etc/UTC"))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    billing_metric_definition_rule(code, aggregation, field, requested, valid)
))]
pub fn billing_metric_definition(
    code: Option<&str>,
    aggregation: Option<&str>,
    field: Option<&str>,
    requested: &str,
) -> bool {
    code == Some(requested) && aggregation == Some("sum_agg") && field == Some("quantity")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PlanCharge<'a> {
    pub nested_code: Option<&'a str>,
    pub direct_code: Option<&'a str>,
    pub model: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    billing_standard_charge_rule(charges@, requested, valid)
))]
pub fn billing_standard_charge(charges: &[PlanCharge<'_>], requested: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= charges.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] charge_matches(&charges@[i], requested),
        decreases charges.len() - index
    ))]
    while index < charges.len() {
        let charge = &charges[index];
        if (charge.nested_code == Some(requested) || charge.direct_code == Some(requested))
            && charge.model == Some("standard")
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(charge_matches(&charges@[index as int], requested));
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PostReply {
    Acknowledged,
    OutcomeUnknown,
    Rejected,
}

// HTTP status class boundaries are defined in RFC 9110, section 15.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures billing_post_reply_rule(status, reply)))]
pub fn billing_post_reply(status: u16) -> PostReply {
    if 500 <= status && status <= 599 {
        PostReply::OutcomeUnknown
    } else if 200 <= status && status <= 299 {
        PostReply::Acknowledged
    } else {
        PostReply::Rejected
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures billing_reply_bytes_rule(length, chunk, fits)))]
pub fn billing_reply_bytes(length: usize, chunk: usize) -> bool {
    const MAX_RESPONSE_BYTES: usize = 1_048_576;
    length <= MAX_RESPONSE_BYTES && chunk <= MAX_RESPONSE_BYTES - length
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BillingClaim<Delivery, Error> {
    Deliver(Delivery),
    Empty,
    ReportError(Error),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures billing_claim_rule(result, plan)))]
pub fn billing_claim<Delivery, Error>(
    result: Result<Option<Delivery>, Error>,
) -> BillingClaim<Delivery, Error> {
    match result {
        Ok(Some(delivery)) => BillingClaim::Deliver(delivery),
        Ok(None) => BillingClaim::Empty,
        Err(error) => BillingClaim::ReportError(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FrozenBillingPlan<Batch> {
    Reuse(Batch),
    Invalid,
    Freeze,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures billing_frozen_batch_rule(decoded, plan)))]
pub fn billing_frozen_batch<Batch, Error>(
    decoded: Option<Result<Batch, Error>>,
) -> FrozenBillingPlan<Batch> {
    match decoded {
        Some(Ok(batch)) => FrozenBillingPlan::Reuse(batch),
        Some(Err(_)) => FrozenBillingPlan::Invalid,
        None => FrozenBillingPlan::Freeze,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageWorker {
    Projection,
    Meter,
    RawExport,
    BillingExport,
}

#[cfg_attr(verus_keep_ghost, verus_spec(workers => ensures
    billing_worker_schedule_rule(projection, raw, billing, workers@)
))]
pub fn billing_worker_schedule(projection: bool, raw: bool, billing: bool) -> [Option<UsageWorker>; 4] {
    [
        if projection { Some(UsageWorker::Projection) } else { None },
        Some(UsageWorker::Meter),
        if raw { Some(UsageWorker::RawExport) } else { None },
        if billing { Some(UsageWorker::BillingExport) } else { None },
    ]
}
