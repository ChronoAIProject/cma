verus! {

pub open spec fn billing_batch_plan_rule(
    version: u8,
    retained_url: &str,
    config_url: &str,
    retained_owner: &str,
    event_owner: &str,
    events: usize,
    plan: BatchPlan,
) -> bool {
    let target = version == 1 && retained_url@ == config_url@;
    let owner = retained_owner@ == event_owner@;
    match plan {
        BatchPlan::TargetChanged => !target,
        BatchPlan::OwnerMismatch => target && !owner,
        BatchPlan::NoEvents => target && owner && events == 0,
        BatchPlan::VerifyProvider => target && owner && events != 0,
    }
}

pub open spec fn wire_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(value) => Some(value@), None => None }
}

pub open spec fn billing_subscription_rule(
    observed: &Subscription, id: &str, owner: &str, plan: &str, valid: bool,
) -> bool {
    valid <==> wire_text(observed.id) == Some(id@)
        && wire_text(observed.owner) == Some(owner@)
        && wire_text(observed.plan) == Some(plan@)
        && wire_text(observed.status) == Some("active"@)
        && wire_text(observed.timing) == Some("calendar"@)
}

pub open spec fn billing_customer_rule(id: Option<&str>, timezone: Option<&str>, owner: &str, valid: bool) -> bool {
    valid <==> wire_text(id) == Some(owner@)
        && (wire_text(timezone) == Some("UTC"@) || wire_text(timezone) == Some("Etc/UTC"@))
}

pub open spec fn billing_metric_definition_rule(
    code: Option<&str>, aggregation: Option<&str>, field: Option<&str>, requested: &str, valid: bool,
) -> bool {
    valid <==> wire_text(code) == Some(requested@)
        && wire_text(aggregation) == Some("sum_agg"@)
        && wire_text(field) == Some("quantity"@)
}

pub open spec fn charge_matches(charge: &PlanCharge, requested: &str) -> bool {
    wire_text(charge.model) == Some("standard"@)
        && (wire_text(charge.nested_code) == Some(requested@)
            || wire_text(charge.direct_code) == Some(requested@))
}

pub open spec fn billing_standard_charge_rule(charges: Seq<PlanCharge>, requested: &str, valid: bool) -> bool {
    valid <==> exists |i: int| 0 <= i < charges.len() && #[trigger] charge_matches(&charges[i], requested)
}

pub open spec fn billing_post_reply_rule(status: u16, reply: PostReply) -> bool {
    match reply {
        PostReply::Acknowledged => 200 <= status < 300,
        PostReply::OutcomeUnknown => 500 <= status < 600,
        PostReply::Rejected => !(200 <= status < 300) && !(500 <= status < 600),
    }
}

pub open spec fn billing_reply_bytes_rule(length: usize, chunk: usize, fits: bool) -> bool {
    fits <==> (length as int) + (chunk as int) <= 1048576
}

pub open spec fn billing_claim_rule<D, E>(result: Result<Option<D>, E>, plan: BillingClaim<D, E>) -> bool {
    match plan {
        BillingClaim::Deliver(delivery) => result == Ok(Some(delivery)),
        BillingClaim::Empty => result == Ok(None),
        BillingClaim::ReportError(error) => result == Err(error),
    }
}

pub open spec fn billing_frozen_batch_rule<B, E>(decoded: Option<Result<B, E>>, plan: FrozenBillingPlan<B>) -> bool {
    match plan {
        FrozenBillingPlan::Reuse(batch) => decoded == Some(Ok(batch)),
        FrozenBillingPlan::Invalid => decoded is Some && decoded->Some_0 is Err,
        FrozenBillingPlan::Freeze => decoded is None,
    }
}

pub open spec fn billing_worker_schedule_rule(
    projection: bool, raw: bool, billing: bool, workers: Seq<Option<UsageWorker>>,
) -> bool {
    workers.len() == 4 && workers[1] == Some(UsageWorker::Meter)
        && (workers[0] == Some(UsageWorker::Projection) <==> projection)
        && (workers[0].is_none() <==> !projection)
        && (workers[2] == Some(UsageWorker::RawExport) <==> raw)
        && (workers[2].is_none() <==> !raw)
        && (workers[3] == Some(UsageWorker::BillingExport) <==> billing)
        && (workers[3].is_none() <==> !billing)
}

}
